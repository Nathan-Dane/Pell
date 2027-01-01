//! The Files sidebar beside the document. It docks where the editor keeps its
//! minimum width and otherwise opens as a sheet over the document. Either can
//! fill the window's width, which covers the document as a sheet does. This owns
//! its visibility, focus and controls. The window's browser owns the folder it
//! shows. File activation goes through the window's checked open path.
use super::{
    ButtonKind, ControlId, Host, Palette, button,
    controls::{self, BUTTON_BORDER},
    desktop,
    field::search::{self, Fit, Search},
    files, frame,
    icon::{Hint, Icon, lead},
    modal, surfaces,
};
use gpui::{
    AnyElement, Context, Div, FocusHandle, FontWeight, KeyDownEvent, Keystroke, Pixels, Role,
    SharedString, Size, Stateful, Task, Window, accesskit, div, prelude::*, px, rgb,
};
use pell_design::{
    appearance::SurfaceRole,
    placement::{
        browser::{
            self, Area, Button, Contents, DEFAULT_WIDTH, ListEnd, LocationRow, PANEL_PADDING,
            PANEL_RADIUS, Placement, ROW_RADIUS, TOOL_RADIUS,
        },
        panels::Bounds,
    },
};
use pell_views::{
    operations::OpenId,
    presentation::{CloseRequest, Intent, files::labels as text, sidebar::Location},
    tool::Tool,
    window::{
        Screen, SidebarAction, SidebarMode as Mode,
        browser::{Browser, PathTarget, ShowState, ShowToken},
    },
};
use std::{
    path::PathBuf,
    sync::{Arc, Weak},
    time::Duration,
};

mod line;
mod lines;
mod popup;
mod resize;
mod tree;

/// The Files control in the header.
pub(super) const FILES_BUTTON: ControlId = ("desktop", 0);
const BACK: usize = 0;
const BROWSE: usize = 1;
const CLEAR: usize = 2;
const SORT: usize = 3;
/// Stands where the tree goes until a folder is chosen.
const CHOOSE: usize = 4;
/// The action in the line below the tree.
const LINE: usize = 5;
/// The resizable edge comes last in the focus order.
const SPLITTER: usize = 6;
/// The items of the open menu.
const FIRST_ITEM: usize = 7;
/// How long a line that only reports stays. One that asks waits for an answer.
const REPORT_TIME: Duration = Duration::from_secs(6);
/// The narrowest place for file messages beside a sheet. The default width
/// leaves more in the smallest window. A wider sheet lists them inside.
const NOTICE_LANE: f32 = 156.;

fn control_id(slot: usize) -> ControlId {
    ("sidebar", slot)
}

/// Place a child where the design puts it, inside a parent that starts here.
fn within<E: Styled>(child: E, area: Area, (left, top): (f32, f32)) -> E {
    child
        .absolute()
        .left(px(area.left - left))
        .top(px(area.top - top))
        .w(px(area.width))
        .h(px(area.height))
}

/// Compare the shaped name with its label box, after icons and controls have
/// taken their room. These display labels escape native line breaks.
fn name_clipped(
    window: &Window,
    name: &SharedString,
    room: f32,
    size: f32,
    weight: FontWeight,
) -> bool {
    let mut run = window.text_style().to_run(name.len());
    run.font.weight = weight;
    window
        .text_system()
        .shape_line(name.clone(), px(size), &[run], None)
        .width
        > px(room)
}

/// Where the focus is when Escape arrives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Focus {
    Search,
    /// Another control in Files, or its tree.
    Files,
    /// The header, or nothing Files owns.
    Outside,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Escape {
    /// Empty the search and stay there, even when it is already empty.
    Clear,
    Close,
}

/// What Escape does without a menu open. A sheet closes from anywhere in the
/// window. A dock and the wide full sidebar only close from inside.
fn escape(narrow_cover: bool, focus: Focus) -> Option<Escape> {
    match focus {
        Focus::Search => Some(Escape::Clear),
        Focus::Files => Some(Escape::Close),
        Focus::Outside => narrow_cover.then_some(Escape::Close),
    }
}

/// Whether a control must wait. A menu or panel is above everything. Files only
/// covers the document, so the header's own controls keep working.
fn blocked(menu: bool, covered: bool, header: bool) -> bool {
    menu || (covered && !header)
}

/// Whether lost focus belongs to the search. Under a cover there is no text to
/// return to, so the search takes it unless another control in the header does.
/// A dock only recovers focus that one of its own controls had, while its search
/// can still take over.
pub(super) fn takes_lost_focus(
    sheet: bool,
    owned: bool,
    header: bool,
    search_rendered: bool,
) -> bool {
    (sheet && !header) || (owned && search_rendered)
}

/// One of the measured buttons above the tree.
struct ToolButton {
    slot: usize,
    label: SharedString,
    place: Button,
    radius: f32,
    icon: Icon,
    activate: fn(&mut Host, &mut Window, &mut Context<Host>),
}

#[derive(Clone, Copy)]
struct ListedFocus {
    generation: u64,
    row: Option<(u64, pell_views::presentation::sidebar::Target)>,
}

/// Kept by this window, never sent to the menu renderer. A label cannot
/// identify a document, and Save As can change the path of the same document.
#[derive(Debug, Eq, PartialEq)]
struct ShowOffer {
    document: OpenId,
    path: PathBuf,
}

impl ShowOffer {
    fn matches(&self, document: OpenId, path: &std::path::Path) -> bool {
        self.document == document && self.path.as_os_str() == path.as_os_str()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ShowFocus {
    Follow,
    Suspended,
    Lost,
}

/// Finding the document in front in the tree. The browser owns the walk. This
/// ties it to that document and to the focus, and holds what the line says.
struct Showing {
    document: OpenId,
    path: PathBuf,
    name: String,
    line: Option<ShowLine>,
    /// Ends a line that only reports. A timer holds its ticket weakly, so one
    /// that outlives its line ends nothing.
    limit: Option<Arc<()>>,
    timer: Option<Task<()>>,
}

impl Showing {
    fn new(document: OpenId, path: PathBuf) -> Self {
        let name = path.file_name().unwrap_or(path.as_os_str());
        Self {
            document,
            name: CloseRequest::native_label(name),
            path,
            line: None,
            limit: None,
            timer: None,
        }
    }

    /// Whether the line waits for an answer.
    fn asks(&self) -> bool {
        self.line.as_ref().is_some_and(|line| line.action.is_some())
    }

    /// Whether the line only reports how the request ended.
    fn reports(&self) -> bool {
        self.line.is_some() && !self.asks()
    }

    /// Keep a prompt only while the browser still asks the same question.
    /// A listing can complete under the popup. Restart an unanswered walk
    /// against the freshly requested folders rather than using that result.
    fn resume_after_refresh(&self, browser: &mut Browser) -> bool {
        if let Some(line) = &self.line {
            return line.action.is_some()
                && ShowLine::new(browser.show_state(), &self.name, browser).as_ref() == Some(line);
        }
        if *browser.show_state() == ShowState::Idle {
            return false;
        }
        browser.show(&self.path);
        true
    }

    /// Change the line. Return the ticket for its time limit if it has one.
    fn say(&mut self, line: Option<ShowLine>) -> Option<Weak<()>> {
        self.line = line;
        self.timer = None;
        self.limit = self.reports().then(|| Arc::new(()));
        self.limit.as_ref().map(Arc::downgrade)
    }

    fn expires(&self, ticket: &Weak<()>) -> bool {
        self.limit
            .as_ref()
            .is_some_and(|limit| std::ptr::eq(Arc::as_ptr(limit), ticket.as_ptr()))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ShowLine {
    text: SharedString,
    /// What the person can allow, and the request that asked.
    action: Option<(ShowToken, SharedString)>,
}

impl ShowLine {
    fn new(state: &ShowState, name: &str, browser: &Browser) -> Option<Self> {
        let (text, action) = match state {
            ShowState::Idle | ShowState::Listed(_) | ShowState::Waiting => return None,
            ShowState::Filtered(token) => (
                text::show_filtered(name),
                Some((*token, text::CLEAR_SEARCH.into())),
            ),
            ShowState::Outside(token) => {
                let places = browser.places();
                let (picked, current) = (places.first()?, places.last()?);
                (
                    text::show_outside(name, &current.location.label),
                    Some((*token, text::browse_named(&picked.location.label).into())),
                )
            }
            ShowState::Missing(folder) => (text::show_missing(name, folder), None),
            ShowState::Failed(folder, _) => (text::show_failed(folder), None),
        };
        Some(Self {
            text: text.into(),
            action,
        })
    }
}

/// The window's shortcut for Show in Files.
fn show_shortcut(key: &Keystroke) -> bool {
    let m = key.modifiers;
    let primary = if cfg!(target_os = "macos") {
        m.platform && !m.control && !m.function
    } else {
        m.control && !m.platform
    };
    primary && m.shift && !m.alt && key.key == "j"
}

/// Whether a key asks for Show in Files. While an input method holds text in the
/// search, the key belongs to the platform.
fn show_requested(key: &Keystroke, menu: bool, composing: bool) -> bool {
    show_shortcut(key) && !menu && !composing
}

struct PathCopy {
    target: PathTarget,
    ticket: Arc<()>,
    feedback: u64,
}

/// A pending filter still paints old rows. Wait for the new projection before
/// accepting their names for a clipboard write.
pub(super) fn path_copy_current(browser: &Browser, target: PathTarget) -> bool {
    browser.is_path_target(target) && (target.entry().is_none() || !browser.is_filter_pending())
}

/// Whether Files is showing. A dock that folds away in a narrow window returns
/// with the space. Leaving a sheet closes Files, so nothing returns.
pub(super) struct Sidebar {
    pub(super) menu_factory: Option<crate::menu::Factory>,
    // Keep an invalidated request until delivery so it can never fall back
    // to the ordinary focus rule after the tree loses focus.
    listed: Option<ListedFocus>,
    // A row change cancels activation, but the key can still repeat.
    held_enter: bool,
    held_space: bool,
    file_key: Option<(u64, pell_views::presentation::sidebar::Target, bool)>,
    open: bool,
    sheet: bool,
    fits: bool,
    /// Fill the window's width instead. Hiding Files always clears this.
    full: bool,
    /// The chosen width from the window's edge. A narrow window can show less.
    width: f32,
    drag: Option<resize::Drag>,
    /// A completed click on the edge, which a second one can follow.
    clicked: Option<resize::Click>,
    /// The search and tree, once Files has been opened.
    view: Option<tree::View>,
    popup: Option<popup::Popup>,
    showing: Option<Showing>,
    /// The system's folder picker is open.
    picking: bool,
    /// Why the last folder choice failed. The next attempt clears it. A folder
    /// that could not be read reports through the browser's own state.
    choice_failure: Option<&'static str>,
    // Keep the queued exchange alive through menu dismissal and retire it
    // as soon as the browser no longer vouches for its displayed target.
    path_copy: Option<PathCopy>,
    pub(super) path_reveal: bool,
    pub(super) path_news: Option<SharedString>,
    path_warning: Option<frame::FileNotice>,
    path_feedback: u64,
    /// Changes with the mode or a newly opened menu, so old input cannot act.
    epoch: u64,
}

impl Default for Sidebar {
    fn default() -> Self {
        Self {
            menu_factory: None,
            listed: None,
            held_enter: false,
            held_space: false,
            file_key: None,
            open: false,
            sheet: false,
            fits: false,
            full: false,
            width: DEFAULT_WIDTH,
            drag: None,
            clicked: None,
            view: None,
            popup: None,
            showing: None,
            picking: false,
            choice_failure: None,
            path_copy: None,
            path_reveal: false,
            path_news: None,
            path_warning: None,
            path_feedback: 0,
            epoch: 0,
        }
    }
}

impl Sidebar {
    // A stationary pointer can still be over the row behind the menu.
    fn show_hints(&self, live: bool) -> bool {
        live && self.popup.is_none()
    }

    pub(super) fn begin_path_feedback(&mut self) -> u64 {
        self.path_feedback += 1;
        self.path_warning = None;
        self.path_news = None;
        self.path_feedback
    }

    pub(super) fn path_feedback_current(&self, feedback: u64) -> bool {
        self.path_feedback == feedback
    }

    pub(super) fn warn_path(&mut self, warning: frame::FileNotice) {
        self.path_warning = Some(warning);
    }

    pub(super) fn begin_path_copy(
        &mut self,
        target: PathTarget,
        feedback: u64,
    ) -> Option<Weak<()>> {
        if self.path_copy.is_some() {
            return None;
        }
        let ticket = Arc::new(());
        let queued = Arc::downgrade(&ticket);
        self.path_copy = Some(PathCopy {
            target,
            ticket,
            feedback,
        });
        Some(queued)
    }

    fn retire_stale_path_copy(&mut self, browser: &Browser) {
        if self
            .path_copy
            .as_ref()
            .is_some_and(|copy| !path_copy_current(browser, copy.target))
        {
            self.path_copy = None;
        }
    }

    /// Only the owner of the current slot can free it. A later attempted path
    /// action may already have reported a result while this one was running.
    pub(super) fn finish_path_copy(&mut self, ticket: &Weak<()>, browser: &Browser) -> bool {
        let Some(copy) = self
            .path_copy
            .as_ref()
            .filter(|copy| std::ptr::eq(Arc::as_ptr(&copy.ticket), ticket.as_ptr()))
        else {
            return false;
        };
        let current =
            path_copy_current(browser, copy.target) && self.path_feedback_current(copy.feedback);
        self.path_copy = None;
        current
    }

    fn press_file(&mut self, entry: pell_views::presentation::sidebar::Target, enter: bool) {
        // A previous click may finish during this key press. It must not
        // move focus to an editor that would receive the remaining repeats.
        self.cancel_activation();
        if enter {
            self.held_enter = true;
        } else {
            self.held_space = true;
        }
        self.file_key = Some((self.epoch, entry, enter));
    }

    pub(super) fn holds_file_key(&self, key: &str) -> bool {
        match key {
            "enter" => self.held_enter,
            "space" => self.held_space,
            _ => false,
        }
    }

    // Release and consume the press together. A sheet and the window can
    // share a capture element, so separate callbacks cannot assume an order.
    fn release_file_key(
        &mut self,
        key: &str,
    ) -> Option<(u64, pell_views::presentation::sidebar::Target)> {
        match key {
            "enter" => self.held_enter = false,
            "space" => self.held_space = false,
            _ => return None,
        }
        let (epoch, entry, enter) = self.file_key.take()?;
        (enter == (key == "enter") && !self.held_enter && !self.held_space)
            .then_some((epoch, entry))
    }

    pub(super) fn deactivate_files(&mut self) {
        self.held_enter = false;
        self.held_space = false;
        self.cancel_activation();
        self.showing = None;
    }

    fn accepts_file_activation(&mut self) -> bool {
        if self.held_enter || self.held_space {
            self.cancel_activation();
            return false;
        }
        true
    }

    fn cancel_activation(&mut self) {
        self.file_key = None;
        if let Some(claim) = &mut self.listed {
            claim.row = None;
        }
    }

    fn mode(&self) -> Mode {
        let shown = if self.fits { self.open } else { self.sheet };
        match (shown, self.full, self.fits) {
            (false, ..) => Mode::Hidden,
            (true, true, _) => Mode::Full,
            (true, false, true) => Mode::Dock,
            (true, false, false) => Mode::Sheet,
        }
    }

    /// Whether Files keeps input from the document it covers.
    fn covers(&self) -> bool {
        matches!(self.mode(), Mode::Sheet | Mode::Full)
    }

    /// Whether it covers a window too narrow for a dock. Only then does a press
    /// beside it close Files.
    fn covers_narrow(&self) -> bool {
        self.covers() && !self.fits
    }

    fn visible(&self) -> bool {
        self.mode() != Mode::Hidden
    }

    pub(super) fn epoch(&self) -> u64 {
        self.epoch
    }

    /// Whether a control painted at this epoch can still act. An open menu
    /// takes input from everything here except its own items.
    fn admits(&self, epoch: u64, slot: Option<usize>) -> bool {
        let item = slot.is_some_and(|slot| slot >= FIRST_ITEM);
        self.epoch == epoch && self.popup.is_some() == item
    }

    /// Mouse-down moves focus before the click mounts the menu. A render
    /// or a listing in that gap must neither retire Show nor take focus back.
    fn show_focus(
        &self,
        press: Option<modal::Target>,
        sort_focused: bool,
        owner_focused: bool,
    ) -> ShowFocus {
        if self.popup.is_some() {
            return if owner_focused {
                ShowFocus::Suspended
            } else {
                ShowFocus::Lost
            };
        }
        if sort_focused || matches!(press, Some(modal::Target::Sidebar(_, SORT))) {
            return if sort_focused && press == Some(modal::Target::Sidebar(self.epoch, SORT)) {
                ShowFocus::Suspended
            } else {
                ShowFocus::Lost
            };
        }
        if owner_focused {
            ShowFocus::Follow
        } else {
            ShowFocus::Lost
        }
    }

    fn change(&mut self, change: impl FnOnce(&mut Self)) -> bool {
        let before = self.mode();
        change(self);
        self.full &= self.visible();
        let mode = self.mode();
        let changed = mode != before;
        if changed {
            if mode == Mode::Hidden {
                self.showing = None;
                self.path_copy = None;
            }
            self.epoch += 1;
            self.popup = None;
            self.end_drag();
        }
        changed
    }

    /// Follow the window's width. A dock in use becomes a sheet. An idle one
    /// folds away and returns with the space. The full sidebar stays full, and
    /// only what it restores to changes.
    fn settle(&mut self, fits: bool, focused: bool) -> bool {
        self.change(|sidebar| {
            if fits == sidebar.fits {
                return;
            }
            sidebar.fits = fits;
            if fits {
                sidebar.open |= sidebar.sheet;
                sidebar.sheet = false;
            } else {
                sidebar.sheet = sidebar.open && (focused || sidebar.full);
            }
        })
    }

    fn show(&mut self) {
        self.change(|sidebar| {
            if sidebar.fits {
                sidebar.open = true;
            } else {
                sidebar.sheet = true;
            }
        });
    }

    fn close(&mut self) {
        self.change(|sidebar| {
            sidebar.open = false;
            sidebar.sheet = false;
        });
    }

    /// Apply the admitted direction after the menu has returned focus.
    /// The current fit determines whether Restore reveals a dock or sheet.
    fn apply_size(&mut self, action: SidebarAction) {
        if self.mode().size_action() == Some(action) {
            self.change(|sidebar| sidebar.full = action == SidebarAction::Full);
        }
    }

    #[cfg(test)]
    fn toggle_full(&mut self) {
        if let Some(action) = self.mode().size_action() {
            self.apply_size(action);
        }
    }

    /// Uncover the document. A wide window keeps the dock. A narrow one closes
    /// Files, unless its dock had already folded away.
    pub(super) fn dismiss_sheet(&mut self) -> bool {
        self.change(|sidebar| {
            sidebar.open &= !sidebar.sheet;
            sidebar.sheet = false;
            sidebar.full = false;
        })
    }

    /// Where Files goes in this window, whether or not it is showing. The panel,
    /// the document pane and the resizable edge all come from here.
    fn place(&self, client: Size<Pixels>, depth: Pixels) -> Placement {
        let client = (client.width.into(), client.height.into());
        let place = browser::place(client, depth.into(), self.width);
        if self.full { place.full() } else { place }
    }

    /// The document's horizontal bounds in window coordinates. It stays where
    /// it is behind the full sidebar.
    fn pane(&self, place: &Placement) -> Bounds {
        match self.mode() {
            Mode::Dock => place.pane,
            Mode::Full if self.fits => place.pane,
            Mode::Hidden | Mode::Sheet | Mode::Full => Bounds {
                start: 0.,
                end: place.pane.end,
            },
        }
    }
}

/// What stands above the search. The folder on show is always named. Earlier
/// locations are limited, so any folder can be without a way back.
fn location_parts(browser: &Browser) -> LocationRow {
    if browser.can_go_back() {
        LocationRow::CurrentWithBack
    } else if browser.state().is_some() {
        LocationRow::Current
    } else {
        LocationRow::Hidden
    }
}

/// Whether file messages fit between a sheet and the window's edge.
fn notices_beside(place: &Placement) -> bool {
    place.pane.end - place.panel.right() >= NOTICE_LANE
}

/// The one surface that shows file messages while Files is in this form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NoticePlace {
    Document,
    BesideSheet,
    InSheet,
}

impl NoticePlace {
    fn new(sidebar: &Sidebar, place: &Placement) -> Self {
        if !sidebar.covers() {
            Self::Document
        } else if notices_beside(place) {
            Self::BesideSheet
        } else {
            Self::InSheet
        }
    }
}

impl Host {
    /// Whether a sheet or the full sidebar covers the document.
    pub(super) fn sheet_open(&self) -> bool {
        self.sidebar.covers()
    }

    pub(super) fn sidebar_menu_open(&self) -> bool {
        self.sidebar.popup.is_some()
    }

    /// Whether a menu or panel keeps input from everything else, including the
    /// header.
    pub(super) fn menu_open(&self) -> bool {
        self.settings_open() || self.panel.is_some() || self.sidebar_menu_open()
    }

    /// Whether a menu, panel or sheet keeps input from the document.
    pub(super) fn modal_open(&self) -> bool {
        blocked(self.menu_open(), self.sheet_open(), false)
    }

    /// Whether a control for this intent must wait. New and File menus belong to
    /// the header, and every other intent to the document.
    pub(super) fn control_blocked(&self, intent: Intent) -> bool {
        blocked(self.menu_open(), self.sheet_open(), intent.is_new())
    }

    /// Where focus meant for a covered document goes instead.
    pub(super) fn cover_focus(&self, cx: &gpui::App) -> Option<FocusHandle> {
        let view = self.sidebar.view.as_ref()?;
        self.sheet_open()
            .then(|| view.search.read(cx).focus().clone())
    }

    pub(super) fn document_pane(&self, window: &Window) -> Bounds {
        self.sidebar.pane(&self.sidebar_place(window))
    }

    /// Whether the document is scrolled sideways. Its text otherwise starts to
    /// the right of a dock. Wrapped notes never scroll that way.
    fn text_beneath_dock(&self) -> bool {
        match self.sessions.active() {
            Some(crate::Screen::Example(presenter)) => {
                presenter.source_capture().is_some() && self.editor.scrolled_sideways()
            }
            Some(crate::Screen::Inspection(_)) => self.scroll.offset().x < px(0.),
            _ => false,
        }
    }

    fn sidebar_place(&self, window: &Window) -> Placement {
        let depth = self.chrome(window).depth;
        self.sidebar.place(window.viewport_size(), depth)
    }

    pub(super) fn sidebar_picking(&self) -> bool {
        self.sidebar.picking
    }

    pub(super) fn retire_sidebar_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar.epoch += 1;
        if let Some(view) = &self.sidebar.view {
            view.search
                .update(cx, |field, cx| field.end_input(window, cx));
        }
    }

    /// Whether nothing above the sidebar owns input.
    fn sidebar_ready(&self) -> bool {
        self.files.is_some()
            && self.panel.is_none()
            && self.dialog.is_none()
            && self.opening.is_none()
            && !self.file_locked()
            && self.file_lifecycle.review().is_none()
    }

    pub(super) fn sidebar_current(&self, epoch: u64) -> bool {
        self.sidebar.admits(epoch, None) && self.sidebar_ready()
    }

    pub(super) fn can_deliver_reveal(
        &self,
        epoch: u64,
        target: PathTarget,
        window: &Window,
        cx: &gpui::App,
    ) -> bool {
        let browser = self.sessions.browser();
        let still_focused = match target.entry() {
            Some(entry) => {
                self.tree_focus()
                    .is_some_and(|tree| tree.is_focused(window))
                    && browser
                        .focused_row()
                        .and_then(|row| browser.row(row))
                        .is_some_and(|row| row.target == entry)
            }
            None => self.sidebar_focused(window, cx),
        };
        still_focused
            && browser.is_path_target(target)
            && self.sidebar_current(epoch)
            && self.sidebar.visible()
            && window.is_window_active()
    }

    /// Like `sidebar_current`, for a control that can be an item of a menu.
    pub(super) fn sidebar_slot_current(&self, epoch: u64, slot: usize) -> bool {
        self.sidebar.admits(epoch, Some(slot)) && self.sidebar_ready()
    }

    fn sidebar_control_focused(&self, slot: usize, window: &Window) -> bool {
        self.buttons
            .get(&control_id(slot))
            .is_some_and(|focus| focus.is_focused(window))
    }

    pub(super) fn sidebar_owns(&self, focus: &FocusHandle, cx: &gpui::App) -> bool {
        self.sidebar
            .view
            .as_ref()
            .is_some_and(|view| view.tree == *focus || view.search.read(cx).focus() == focus)
            || (0..FIRST_ITEM + self.sidebar.popup.as_ref().map_or(0, popup::Popup::count))
                .any(|slot| self.buttons.get(&control_id(slot)) == Some(focus))
    }

    pub(super) fn sidebar_focused(&self, window: &Window, cx: &gpui::App) -> bool {
        window
            .focused(cx)
            .is_some_and(|focus| self.sidebar_owns(&focus, cx))
    }

    /// The search, or the open menu, when it should take over focus that left
    /// the window's controls.
    pub(super) fn sidebar_fallback(&self, window: &Window, cx: &gpui::App) -> Option<FocusHandle> {
        if !self.sidebar.visible() || !self.sidebar_ready() {
            return None;
        }
        if self.sidebar.popup.is_some() {
            return self.buttons.get(&control_id(FIRST_ITEM)).cloned();
        }
        let search = self.sidebar.view.as_ref()?.search.read(cx).focus().clone();
        let owned = self.sidebar_focused(window, cx);
        let header = window
            .focused(cx)
            .is_some_and(|focus| self.header_fallback(&focus, window).is_some());
        let rendered = search.is_rendered(window);
        takes_lost_focus(self.sheet_open(), owned, header, rendered).then_some(search)
    }

    /// Match the sidebar to the window before anything is placed.
    pub(super) fn settle_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.files.is_none() {
            self.sidebar.popup = None;
            return;
        }
        // A decision, a native picker or the progress of a launch replaces what
        // covers the document. A menu from the header opens over it.
        let replaced = self.dialog.is_some()
            || self.opening.is_some()
            || (self.file_locked() && !self.settings_open())
            || self.file_lifecycle.review().is_some();
        let mut changed = replaced && self.sidebar.dismiss_sheet();
        if !self.sidebar_ready() {
            self.sidebar.end_drag();
        }
        self.sidebar
            .check_drag(window.viewport_size(), window.scale_factor());
        let fits = self.sidebar_place(window).docked;
        let focused = self.sidebar_focused(window, cx);
        changed |= self.sidebar.settle(fits, focused);
        if changed
            && self.modal_press.as_ref().is_some_and(|press| {
                use modal::Target::{Files, Folder, FolderOptions, Sidebar};
                matches!(
                    press.target(),
                    Sidebar(..) | Files(_) | Folder(..) | FolderOptions(..)
                )
            })
        {
            self.modal_press = None;
        }
        self.settle_popup(window, cx);
        self.settle_show(window, cx);
        // A different control can take focus before GPUI delivers the return.
        if let Some(view) = &mut self.sidebar.view {
            view.keep_scroll_on_focus &= view.tree.is_focused(window);
        }
    }

    /// Where everything goes inside the open panel.
    fn sidebar_contents(&self, window: &Window, cx: &gpui::App) -> Contents {
        let (location, has_filter) = self.sidebar_parts(cx);
        self.sidebar_place(window).contents(location, has_filter)
    }

    /// Whether the location row and Clear show.
    fn sidebar_parts(&self, cx: &gpui::App) -> (LocationRow, bool) {
        let location = location_parts(self.sessions.browser());
        let view = self.sidebar.view.as_ref();
        let has_filter = view.is_some_and(|view| !view.search.read(cx).blank());
        (location, has_filter)
    }

    pub(super) fn apply_folder_order(
        &mut self,
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let browser = self.sessions.browser_mut();
        let row = browser.focused_row();
        browser.set_folders_first(enabled);
        self.browsed(window, cx);
        self.hold_row(row, window);
    }

    /// Show Files. The search, its text and the scroll position survive from the
    /// last visit, and folders that changed since then are listed again.
    fn open_sidebar(&mut self, focus: bool, window: &mut Window, cx: &mut Context<Self>) {
        let search = self.mount_browser(window, cx);
        self.sidebar.show();
        self.sessions.browser_mut().refresh();
        if focus || self.sheet_open() {
            self.press = None;
            self.end_input(window, cx);
            self.tab_navigation = window.last_input_was_keyboard();
            self.focus_control(&search, window, cx);
        }
        self.browsed(window, cx);
    }

    fn toggle_sidebar(&mut self, keyboard: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.sidebar_ready() {
            return;
        }
        if !self.sidebar.visible() {
            self.modal_press = None;
            // A pointer press opens the dock without taking focus. A sheet
            // always takes it, which cancels a mark that survived the press.
            self.open_sidebar(keyboard, window, cx);
            return;
        }
        if self.sheet_open() || self.sidebar_focused(window, cx) {
            self.close_files(window, cx);
        } else {
            self.modal_press = None;
            self.sidebar.close();
            cx.notify();
        }
    }

    fn show_offer(&self) -> Option<ShowOffer> {
        self.files.as_ref()?;
        let document = self.sessions.active_id()?;
        let path = self.sessions.active()?.path()?;
        self.sessions
            .browser()
            .can_show(&path)
            .then_some(ShowOffer { document, path })
    }

    fn show_offer_current(&self, offer: &ShowOffer) -> bool {
        self.show_offer()
            .is_some_and(|live| offer.matches(live.document, &live.path))
    }

    /// Menu admission precedes dismissal. A focus callback can change the
    /// active document before control returns to the Sort button.
    fn show_current_file(
        &mut self,
        offer: ShowOffer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.sidebar_control_focused(SORT, window) && self.start_show(offer, window, cx)
    }

    fn start_show(
        &mut self,
        offer: ShowOffer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !window.is_window_active()
            || !self.sidebar_ready()
            || self.menu_open()
            || self.tabs.menu.is_some()
            || self.search_marked(cx)
            || self.sidebar.picking
            || self.sessions.browser().is_opening()
            || self.sidebar.drag.is_some()
            || self.sidebar.path_copy.is_some()
            || self.sidebar.path_reveal
            || self.sessions.is_terminal()
            || self.sessions.checking_close()
            || self.sessions.pending_review().is_some()
            || self.sessions.opening()
            || self.file_in_flight()
            || self.save_retry.is_some()
            || !self.show_offer_current(&offer)
        {
            return false;
        }
        let composing = matches!(self.sessions.active(), Some(Screen::Example(p))
            if p.source_capture().is_some_and(|input| input.is_marked()));
        if composing || self.table_holds_focus() {
            return true;
        }
        let ShowOffer { document, path } = offer;
        self.cancel_show(window, cx);
        self.cancel_listed_focus();
        self.sessions.yield_focus();
        self.press = None;
        self.modal_press = None;
        self.mount_browser(window, cx);
        if !self.sidebar.visible() {
            self.sidebar.show();
            self.sessions.browser_mut().refresh();
        }
        self.end_input(window, cx);
        self.tab_navigation = window.last_input_was_keyboard();
        self.sessions.browser_mut().show(&path);
        self.sidebar.showing = Some(Showing::new(document, path));
        self.focus_tree_in_place(window, cx);
        self.follow_show(window, cx);
        self.browsed(window, cx);
        true
    }

    /// Whether an input method holds text in the search, wherever the focus is.
    fn search_marked(&self, cx: &gpui::App) -> bool {
        self.sidebar
            .view
            .as_ref()
            .is_some_and(|view| view.search.read(cx).composing())
    }

    /// Focus the tree without bringing another row into view.
    fn focus_tree_in_place(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = &mut self.sidebar.view else {
            return;
        };
        if !view.tree.is_focused(window) {
            view.keep_scroll_on_focus = true;
            let tree = view.tree.clone();
            window.focus(&tree, cx);
        }
    }

    /// Take what the browser found: focus the row once, or say what is in the
    /// way and focus the action that would allow it.
    fn follow_show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = self.show_focus(window);
        let Some(showing) = &mut self.sidebar.showing else {
            return;
        };
        match focus {
            ShowFocus::Suspended => return,
            ShowFocus::Lost => return self.cancel_show(window, cx),
            ShowFocus::Follow => {}
        }
        let browser = self.sessions.browser();
        if let ShowState::Listed(row) = *browser.show_state() {
            self.cancel_show(window, cx);
            let browser = self.sessions.browser_mut();
            if browser.focus(&row)
                && let Some(row) = browser.focused_row()
            {
                self.scroll_tree(row);
            }
            self.tab_navigation |= window.last_input_was_keyboard();
            self.focus_tree_in_place(window, cx);
            cx.notify();
            return;
        }
        let line = ShowLine::new(browser.show_state(), &showing.name, browser);
        if showing.line == line {
            return;
        }
        let limit = showing.say(line);
        let asks = showing.asks();
        showing.timer = limit.map(|ticket| {
            let timer = cx.background_executor().timer(REPORT_TIME);
            cx.spawn_in(window, async move |host, cx| {
                timer.await;
                let _ = host.update_in(cx, |host, window, cx| {
                    let showing = host.sidebar.showing.as_ref();
                    if showing.is_some_and(|showing| showing.expires(&ticket)) {
                        host.cancel_show(window, cx);
                    }
                });
            })
        });
        if asks {
            let focus = self.button_focus(control_id(LINE), cx).clone();
            window.focus(&focus, cx);
        } else {
            self.focus_tree_in_place(window, cx);
        }
        cx.notify();
    }

    /// Do what the line offers and go on with the same request.
    fn continue_show(&mut self, offered: ShowToken, window: &mut Window, cx: &mut Context<Self>) {
        if !self.show_still_current(window, cx) {
            self.cancel_show(window, cx);
            return;
        }
        let current = self
            .sidebar
            .showing
            .as_ref()
            .and_then(|showing| showing.line.as_ref()?.action.as_ref())
            .map(|(token, _)| *token);
        if current != Some(offered) || self.menu_open() {
            return;
        }
        let browser = self.sessions.browser_mut();
        let outside = matches!(browser.show_state(), ShowState::Outside(_));
        if !browser.continue_show(offered) {
            self.cancel_show(window, cx);
            return;
        }
        if outside {
            self.sidebar.choice_failure = None;
            self.scroll_tree(0);
        }
        self.follow_show(window, cx);
        self.browsed(window, cx);
    }

    /// End the request quietly. Its line leaves with it, and gives the focus
    /// back to the tree if it had it.
    fn cancel_show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let showing = self.sidebar.showing.take().is_some();
        if !showing && *self.sessions.browser().show_state() == ShowState::Idle {
            return;
        }
        self.sessions.browser_mut().cancel_show();
        if self.sidebar.visible() && self.sidebar_control_focused(LINE, window) {
            self.focus_tree_in_place(window, cx);
        }
        cx.notify();
    }

    fn show_still_current(&self, window: &Window, cx: &gpui::App) -> bool {
        self.sidebar.showing.as_ref().is_some_and(|showing| {
            window.is_window_active()
                && self.sidebar.visible()
                && self.sidebar_ready()
                && !self.sessions.is_terminal()
                && self.tabs.menu.is_none()
                && !self.search_marked(cx)
                && self.sessions.active_id() == Some(showing.document)
                && self
                    .sessions
                    .active()
                    .and_then(Screen::path)
                    .is_some_and(|path| path.as_os_str() == showing.path.as_os_str())
                && self.sessions.browser().can_show(&showing.path)
        })
    }

    fn show_focus(&self, window: &Window) -> ShowFocus {
        let Some(showing) = &self.sidebar.showing else {
            return ShowFocus::Lost;
        };
        let owner_focused = if let Some(popup) = &self.sidebar.popup {
            (0..popup.count()).any(|item| self.sidebar_control_focused(FIRST_ITEM + item, window))
        } else if showing.asks() {
            self.sidebar_control_focused(LINE, window)
        } else {
            self.tree_focus()
                .is_some_and(|tree| tree.is_focused(window))
        };
        self.sidebar.show_focus(
            self.modal_press.map(|press| press.target()),
            self.sidebar_control_focused(SORT, window),
            owner_focused,
        )
    }

    fn settle_show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.show_focus(window) == ShowFocus::Lost
            || !self.show_still_current(window, cx)
            || *self.sessions.browser().show_state() == ShowState::Idle
        {
            self.cancel_show(window, cx);
        }
    }

    /// Only a checked menu Refresh may resume a suspended request. Keep the
    /// original prompt token. Never reveal a result from the previous listing.
    fn resume_show_after_refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(showing) = &self.sidebar.showing else {
            return;
        };
        if !self.show_still_current(window, cx)
            || !self.sidebar_focused(window, cx)
            || self.menu_open()
            || !showing.resume_after_refresh(self.sessions.browser_mut())
        {
            self.cancel_show(window, cx);
            return;
        }
        if showing.asks() {
            let focus = self.button_focus(control_id(LINE), cx).clone();
            window.focus(&focus, cx);
        } else {
            self.focus_tree_in_place(window, cx);
            self.follow_show(window, cx);
        }
    }

    fn leave_show(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(showing) = &self.sidebar.showing else {
            return false;
        };
        if self.sidebar_menu_open()
            || show_shortcut(&event.keystroke)
            || (self.sidebar_control_focused(LINE, window)
                && matches!(event.keystroke.key.as_str(), "enter" | "space" | "tab"))
        {
            return false;
        }
        let shown = showing.line.is_some();
        self.cancel_show(window, cx);
        shown && modal::Escape::from_event(event).is_some()
    }

    fn show_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !show_requested(
            &event.keystroke,
            self.menu_open() || self.tabs.menu.is_some(),
            self.search_marked(cx),
        ) {
            return;
        }
        // A separate input client such as Find keeps its own keystrokes.
        let owns_key = self.sidebar_focused(window, cx)
            || self.editor.active(window)
            || self.grid_focus.is_focused(window)
            || self
                .buttons
                .get(&crate::inspection::LISTING)
                .is_some_and(|focus| focus.is_focused(window));
        if !owns_key {
            return;
        }
        let Some(offer) = self.show_offer() else {
            return;
        };
        if event.is_held || self.start_show(offer, window, cx) {
            window.prevent_default();
            cx.stop_propagation();
        }
    }

    /// The line below the tree while Show in Files waits for an answer or found
    /// nothing.
    fn show_line(
        &mut self,
        last: bool,
        live: bool,
        p: Palette,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let ShowLine { text, action } = self.sidebar.showing.as_ref()?.line.clone()?;
        let action = action.map(|(token, label)| {
            let face = line::action(label, text.clone(), text::FILES, self.tab_navigation, p, cx);
            self.sidebar_control(face, LINE, live, cx, move |host, window, cx| {
                host.continue_show(token, window, cx);
            })
        });
        let hints = self.sidebar.show_hints(live);
        let line = line::Line { text, last, hints }.face(action, p);
        Some(line.when(live, |el| {
            el.on_mouse_down_out(cx.listener(Self::leave_show_on_press))
        }))
    }

    /// Keep a pending request while the user presses a possible Refresh
    /// trigger. Other presses retire it before a delayed listing can land.
    fn leave_show_on_press(
        &mut self,
        event: &gpui::MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sidebar_menu_open() {
            return;
        }
        let contents = self.sidebar_contents(window, cx);
        let hit = |area: Area| {
            (px(area.left)..px(area.right())).contains(&event.position.x)
                && (px(area.top)..px(area.bottom())).contains(&event.position.y)
        };
        if !hit(contents.sort.target)
            && !contents
                .location
                .is_some_and(|place| hit(place.browse.target))
        {
            self.cancel_show(window, cx);
        }
    }

    /// Using the edge ends the request. A press or a step there leaves the focus
    /// in the tree, where a late reply could still move it to another row.
    fn splitter_ends_show(strip: Stateful<Div>, cx: &Context<Self>) -> Stateful<Div> {
        let strip = strip.capture_any_mouse_down(
            cx.listener(|host, _, window, cx| host.cancel_show(window, cx)),
        );
        [
            accesskit::Action::Focus,
            accesskit::Action::Decrement,
            accesskit::Action::Increment,
        ]
        .into_iter()
        .fold(strip, |strip, action| {
            let host = cx.weak_entity();
            strip.on_a11y_action(action, move |_, window, cx| {
                let _ = host.update(cx, |host, cx| host.cancel_show(window, cx));
            })
        })
    }

    fn focus_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let files = self.button_focus(FILES_BUTTON, cx).clone();
        window.focus(&files, cx);
    }

    /// Close Files and give focus to its button. Leaving for a document goes to
    /// its text instead.
    fn close_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar.close();
        self.modal_press = None;
        self.focus_files(window, cx);
        cx.notify();
    }

    /// Leave a sheet or the full sidebar for the document. In a wide window the
    /// dock stays, at its usual width.
    pub(super) fn leave_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sidebar.dismiss_sheet() {
            self.modal_press = None;
            self.focus_screen(window, cx);
            cx.notify();
        }
    }

    pub(super) fn cancel_listed_focus(&mut self) {
        self.sidebar.cancel_activation();
    }

    pub(super) fn returned_to_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sidebar.visible() {
            self.sessions.browser_mut().refresh_if_idle();
            self.run_browser(window, cx);
        }
    }

    pub(super) fn listed_delivery(
        &mut self,
        generation: u64,
        window: &Window,
        cx: &gpui::App,
    ) -> Option<bool> {
        let claim = self.sidebar.listed?;
        if claim.generation != generation {
            return None;
        }
        self.sidebar.listed = None;
        Some(claim.row.is_some_and(|(epoch, entry)| {
            self.sidebar_current(epoch)
                && self.sidebar.visible()
                && !self.sidebar.picking
                && self.sidebar.drag.is_none()
                && !cx.has_active_drag()
                && window.is_window_active()
                && self
                    .tree_focus()
                    .is_some_and(|tree| tree.is_focused(window))
                && self.focused_file() == Some(entry)
        }))
    }

    /// Capture row and button presses before GPUI can transfer focus. Only a
    /// press that no row took can bubble to the list's empty space.
    fn context_press(
        &mut self,
        epoch: u64,
        event: &gpui::MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !crate::content::table::secondary_press(event) {
            return false;
        }
        window.prevent_default();
        cx.stop_propagation();
        if !self.sidebar_current(epoch) {
            return false;
        }
        self.press = None;
        self.modal_press = None;
        self.sidebar.file_key = None;
        self.end_sidebar_drag(cx);
        true
    }

    fn sidebar_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.escape_sidebar_drag(event, window, cx) {
            return;
        }
        // In a sheet this handler can run before the window repeat guard.
        if self.sidebar.holds_file_key(&event.keystroke.key) {
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        // Controls see this key later and can start their own press.
        files::retire_press(&mut self.modal_press, event);
        files::retire_press(&mut self.sidebar.file_key, event);
        if self.search_composing(window, cx) {
            // The window must not move focus either. Other keys still reach
            // the platform, which may turn them into text.
            if matches!(event.keystroke.key.as_str(), "tab" | "escape") {
                cx.stop_propagation();
            }
            return;
        }
        if self.leave_show(event, window, cx) {
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        // No key passes an open menu to the controls behind it.
        let used = if self.sidebar.popup.is_some() {
            self.popup_key(event, window, cx)
        } else {
            self.splitter_key(event, window, cx)
                || self.escape_sidebar(event, window, cx)
                || self.tree_key(event, window, cx)
        };
        if used {
            window.prevent_default();
            cx.stop_propagation();
        }
    }

    /// Escape empties the focused search. From the rest of Files it closes Files
    /// and leaves the search as it is.
    fn escape_sidebar(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(key) = modal::Escape::from_event(event) else {
            return false;
        };
        let search = self.sidebar.view.as_ref().map(|view| &view.search);
        let focus = if search.is_some_and(|search| search.read(cx).focus().is_focused(window)) {
            Focus::Search
        } else if self.sidebar_focused(window, cx) {
            Focus::Files
        } else {
            Focus::Outside
        };
        let Some(action) = escape(self.sidebar.covers_narrow(), focus) else {
            return false;
        };
        if key == modal::Escape::Fresh {
            match action {
                Escape::Clear => self.clear_search(window, cx),
                Escape::Close => self.close_files(window, cx),
            }
        }
        true
    }

    /// Give the Files button its toggle. A pointer press does not take focus,
    /// so typing continues in the text beside a dock. The platform may already
    /// have finished a composition by the time the press arrives.
    pub(super) fn files_toggle(
        &mut self,
        p: Palette,
        available: bool,
        passive: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let open = self.sidebar.visible();
        let kind = match (available || passive, open) {
            (false, _) => ButtonKind::Disabled,
            (true, true) => ButtonKind::Selected,
            (true, false) => ButtonKind::Quiet,
        };
        let face = button(
            self.tab_navigation,
            cx,
            p,
            "files-toggle",
            text::FILES,
            kind,
        )
        .flex_none();
        if passive {
            return desktop::passive_face(face);
        }
        if !available {
            return face;
        }
        let focus = self.button_focus(FILES_BUTTON, cx).clone();
        self.guarded_toggle(
            face.aria_expanded(open),
            modal::Target::Files(self.sidebar.epoch),
            &focus,
            cx,
            Self::toggle_sidebar,
        )
    }

    fn sidebar_control(
        &mut self,
        face: Stateful<Div>,
        slot: usize,
        live: bool,
        cx: &Context<Self>,
        activate: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        if !live {
            return desktop::passive_face(face);
        }
        let focus = self.button_focus(control_id(slot), cx).clone();
        let target = modal::Target::Sidebar(self.sidebar.epoch, slot);
        self.guarded_action(face, target, &focus, cx, activate)
    }

    fn tool(
        &mut self,
        tool: ToolButton,
        origin: (f32, f32),
        live: bool,
        p: Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let Button { target, icon } = tool.place;
        let id = ("files-tool", tool.slot);
        let kind = ButtonKind::Quiet;
        let face = button(self.tab_navigation, cx, p, id, text::FILES, kind)
            .aria_label(tool.label.clone())
            .p_0()
            .min_w_0()
            .min_h_0()
            .rounded(px(tool.radius));
        let face = within(face, target, origin);
        // Children start inside the border that a button reserves for focus.
        let inset = (target.left + BUTTON_BORDER, target.top + BUTTON_BORDER);
        let label = tool.label;
        self.sidebar_control(face, tool.slot, live, cx, tool.activate)
            .when(self.sidebar.show_hints(live) && tool.slot != BROWSE, |el| {
                el.tooltip(move |_, cx| cx.new(|_| Hint(p, label.clone())).into())
            })
            .child(within(div(), icon, inset).child(lead(tool.icon, p.ink)))
    }

    /// The row above the search, with the way back and the current folder.
    fn location_row(
        &mut self,
        place: browser::Location,
        location: Option<(&Location, bool)>,
        origin: (f32, f32),
        live: bool,
        p: Palette,
        cx: &Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let mut row = Vec::new();
        if let Some(back) = place.back {
            let tool = ToolButton {
                slot: BACK,
                label: Tool::PreviousLocation.label().into(),
                place: back,
                radius: ROW_RADIUS,
                icon: Tool::PreviousLocation.icon(),
                activate: Self::previous_location,
            };
            row.push(self.tool(tool, origin, live, p, cx));
        }
        let (name, path, clipped) = location
            .map_or_else(Default::default, |(location, clipped)| {
                (location.label.clone(), location.full_path.clone(), clipped)
            });
        let label: SharedString = format!("{} · {name}", text::BROWSE_LOCATIONS).into();
        let hint = if clipped {
            label.clone()
        } else {
            text::BROWSE_LOCATIONS.into()
        };
        let tool = ToolButton {
            slot: BROWSE,
            label,
            place: place.browse,
            radius: ROW_RADIUS,
            // The folder on show, not a command.
            icon: Icon::FolderOpen,
            activate: |host, window, cx| host.show_places(popup::Origin::Location, window, cx),
        };
        let target = place.browse.target;
        let inset = (target.left + BUTTON_BORDER, target.top + BUTTON_BORDER);
        let label = within(div(), place.label, inset)
            .flex()
            .items_center()
            .text_size(px(search::TEXT_SIZE))
            .font_weight(FontWeight::NORMAL)
            .child(
                div()
                    .w_full()
                    .truncate()
                    .child(gpui::Text::new_inaccessible(name.into())),
            );
        let open = self.sidebar.opened_from(BROWSE);
        let epoch = self.sidebar.epoch();
        row.push(
            self.tool(tool, origin, live, p, cx)
                .when(live, |el| {
                    el.aria_description(path)
                        .aria_expanded(open)
                        .capture_any_mouse_down(cx.listener(move |host, event, window, cx| {
                            if host.context_press(epoch, event, window, cx) {
                                host.show_location_options(
                                    popup::LocationOrigin::ButtonAt(event.position),
                                    window,
                                    cx,
                                );
                            }
                        }))
                        .when(self.sidebar.show_hints(live), |el| {
                            el.child(
                                div()
                                    .id(("location-hint", usize::from(clipped)))
                                    .absolute()
                                    .inset_0()
                                    .tooltip(move |_, cx| cx.new(|_| Hint(p, hint.clone())).into()),
                            )
                        })
                })
                .child(label),
        );
        row
    }

    /// The search field, in the place Design gives it above the tree.
    fn search_face(
        &self,
        place: &browser::Search,
        origin: (f32, f32),
        live: bool,
        p: Palette,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let field = &self.sidebar.view.as_ref()?.search;
        let search = Search {
            id: "files-search",
            label: text::SEARCH_FILES,
            hint: text::SEARCH_FILES,
            fit: Fit::placed(place),
        };
        Some(within(search.face(field, live, p, cx), place.field, origin))
    }

    /// The controls above the tree, in the order Tab visits them.
    fn sidebar_tools(
        &mut self,
        contents: &Contents,
        location: Option<(&Location, bool)>,
        origin: (f32, f32),
        live: bool,
        p: Palette,
        cx: &Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let mut tools = contents.location.map_or_else(Vec::new, |place| {
            self.location_row(place, location, origin, live, p, cx)
        });
        tools.extend(self.search_face(&contents.search, origin, live, p, cx));
        if let Some(clear) = contents.search.clear {
            let tool = ToolButton {
                slot: CLEAR,
                label: Tool::ClearSearch.label().into(),
                place: clear,
                radius: TOOL_RADIUS,
                icon: Tool::ClearSearch.icon(),
                activate: |host, window, cx| {
                    host.clear_search(window, cx);
                    host.focus_search(window, cx);
                },
            };
            tools.push(self.tool(tool, origin, live, p, cx));
        }
        let tool = ToolButton {
            slot: SORT,
            label: location
                .map_or_else(
                    || Tool::Sort.label().to_owned(),
                    |(location, _)| text::sort_in(&location.label),
                )
                .into(),
            place: contents.sort,
            radius: TOOL_RADIUS,
            icon: Tool::Sort.icon(),
            activate: Self::show_sort,
        };
        let open = self.sidebar.opened_from(SORT);
        let sort = self.tool(tool, origin, live, p, cx);
        tools.push(sort.when(live, |el| el.aria_expanded(open)));
        tools
    }

    /// Keep the pointer from the document that Files covers. The header goes in
    /// front of this, and Files in front of both.
    pub(super) fn sidebar_backdrop(
        &self,
        root: Stateful<Div>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        root.when(self.sheet_open(), |root| {
            root.child(
                div()
                    .absolute()
                    .inset_0()
                    .occlude()
                    .on_any_mouse_down(cx.listener(|host, event, window, cx| {
                        window.prevent_default();
                        controls::clear_focus_cues(host, event, window, cx);
                        // The margin around the wide full sidebar closes nothing.
                        if host.sidebar.covers_narrow() && host.sidebar_ready() {
                            host.close_files(window, cx);
                        }
                        cx.stop_propagation();
                    })),
            )
        })
    }

    /// Place the sidebar in front of the document and header. Behind a menu it
    /// keeps its place but takes no input, as a dock also does behind a decision.
    pub(super) fn sidebar_layer(
        &mut self,
        root: Stateful<Div>,
        p: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        // The shortcut works from the document too, also while Files is hidden.
        let root = root.on_key_down(cx.listener(Self::show_key));
        let mode = self.sidebar.mode();
        if mode == Mode::Hidden || self.sidebar.view.is_none() {
            return root;
        }
        let live = self.sidebar_ready();
        let place = self.sidebar_place(window);
        let notices = NoticePlace::new(&self.sidebar, &place);
        let contents = self.sidebar_contents(window, cx);
        let origin = (place.panel.left, place.panel.top);
        // Describing it builds its path, so do that once for everything here.
        let location = self.sessions.browser().location();
        let location = location.as_ref();
        let named_location = location.map(|location| {
            let clipped = live
                && contents.location.is_some_and(|place| {
                    name_clipped(
                        window,
                        &location.label.as_str().into(),
                        place.label.width,
                        search::TEXT_SIZE,
                        FontWeight::NORMAL,
                    )
                });
            (location, clipped)
        });
        let tools = self.sidebar_tools(&contents, named_location, origin, live, p, cx);
        let warnings = self.sidebar_warnings(
            notices == NoticePlace::InSheet,
            contents.list.width,
            p,
            window,
        );
        let line = self.show_line(warnings.is_none(), live, p, cx);
        let end = if warnings.is_some() || line.is_some() {
            ListEnd::Messages
        } else {
            ListEnd::Panel
        };
        let shown = tree::Shown {
            contents: &contents,
            end,
            location,
        };
        let body = self.tree_body(&shown, live, p, window, cx);
        let role = if mode == Mode::Dock {
            SurfaceRole::Space
        } else {
            SurfaceRole::SpaceSheet
        };
        // The layer is live only over the text view. Elsewhere a dock shows the
        // window's own blur unless a listing has scrolled beneath it.
        let backdrop = if mode == Mode::Dock {
            let capabilities = self.materials.as_ref().map(|m| m.capabilities());
            let host = cx.entity();
            self.local.layer.dock(
                p,
                capabilities.unwrap_or_default(),
                PANEL_RADIUS,
                move |cx| host.read(cx).text_beneath_dock(),
            )
        } else {
            self.local.layer.backdrop(p, role, PANEL_RADIUS)
        };
        let panel = div().id("files-sidebar");
        let panel = if backdrop.is_some() {
            panel
        } else {
            surfaces::paint(panel, surfaces::recipe(p, role))
        };
        // Outside the panel's clip, so its shadow survives.
        let root =
            root.children(backdrop.map(|face| within(div(), place.panel, (0., 0.)).child(face)));
        let panel = within(panel, place.panel, (0., 0.))
            .rounded(px(PANEL_RADIUS))
            .overflow_hidden()
            .text_color(rgb(p.ink))
            .text_size(px(pell_design::LABEL_SIZE))
            .children(tools)
            .child(
                within(div(), contents.list, origin)
                    .flex()
                    .flex_col()
                    .child(body)
                    .children(line)
                    .children(warnings),
            );
        let notices = (notices == NoticePlace::BesideSheet)
            .then(|| self.sheet_notices(place.panel.right(), p, window));
        if !live {
            return root.child(panel).children(notices);
        }
        let panel = panel
            .occlude()
            .role(Role::Navigation)
            .aria_label(text::FILES)
            .when_some(self.sidebar.showing.as_ref(), |el, showing| {
                el.when(showing.line.is_none(), |el| {
                    el.capture_any_mouse_down(cx.listener(Self::leave_show_on_press))
                })
                .on_scroll(cx.listener(
                    |host, event: &gpui::ScrollEvent, window, cx| {
                        let delta = event.delta.pixel_delta(window.line_height());
                        if delta.x != px(0.) || delta.y != px(0.) {
                            host.cancel_show(window, cx);
                        }
                    },
                ))
            })
            .child(desktop::press_release(cx));
        let splitter = self
            .sidebar_splitter(&place, p, window, cx)
            .map(|strip| Self::splitter_ends_show(strip, cx));
        let popup = self.popup_layer(p, window, cx);
        let root = if mode == Mode::Dock {
            let keys = |el: Stateful<Div>| el.capture_key_down(cx.listener(Self::sidebar_key));
            root.child(keys(panel))
                .children(self.sidebar_edge(splitter.map(keys)))
                .children(popup.map(keys))
        } else {
            // The document behind takes no keys, so the root hears every one.
            // Escape closes a sheet from the header too.
            root.capture_key_down(cx.listener(Self::sidebar_key))
                .child(panel)
                .children(notices)
                .children(self.sidebar_edge(splitter))
                .children(popup)
        };
        self.track_sidebar_drag(root, cx)
    }

    /// Files action feedback belongs with the tree. Other file notices join it
    /// in a sheet too wide to leave room beside it.
    fn sidebar_warnings(
        &self,
        in_sheet: bool,
        width: f32,
        p: Palette,
        window: &Window,
    ) -> Option<AnyElement> {
        // Scrolling clips here, so leave a pixel for each message's outline.
        let width = width - 2.;
        let mut notices = Vec::new();
        if let Some(warning) = &self.sidebar.path_warning {
            notices.push(warning.listed_warning("files-path-warning", width, p, window));
        }
        if in_sheet {
            notices.extend(self.listed_file_notices(
                p,
                width,
                self.background_file_feedback(),
                window,
            ));
        }
        (!notices.is_empty()).then(|| {
            div()
                .id("files-warnings")
                // The tree gives way first, down to its last rows. Then these
                // scroll.
                .min_h_0()
                .mt(px(pell_design::ISLAND_INSET))
                .mb(px(PANEL_PADDING))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .p(px(1.))
                .gap(px(pell_design::ISLAND_INSET))
                .children(notices)
                .into_any_element()
        })
    }

    /// File warnings stay readable beside the sheet that covers the document.
    fn sheet_notices(&self, start: f32, p: Palette, window: &Window) -> AnyElement {
        let lane = f32::from(window.viewport_size().width) - start;
        let depth = self.chrome(window).depth;
        let progress = self.background_file_feedback();
        div()
            .absolute()
            .top_0()
            .left(px(start))
            .w(px(lane))
            .h_full()
            .children(self.file_notices(p, lane, depth, progress, window, |_| {}))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::{Messages, messages};
    use pell_views::{
        operations::{FileCompletion, FileKind, FileLifecycle, OpenResult, PickerCompletion},
        presentation::{
            Affinity, Anchor, Presenter, Selection,
            files::{Files, Opened},
        },
        window::{Screen, WindowSessions},
    };
    use std::{fs, io, path::Path};

    fn wide() -> Sidebar {
        let mut sidebar = Sidebar::default();
        sidebar.settle(true, false);
        sidebar
    }

    #[test]
    fn filename_hints_stay_out_of_open_menus() {
        let mut sidebar = Sidebar::default();
        assert!(sidebar.show_hints(true));
        sidebar.show_popup(popup::Popup::at_origin());
        assert!(!sidebar.show_hints(true));
        sidebar.popup = None;
        assert!(sidebar.show_hints(true));
        assert!(!sidebar.show_hints(false));
    }

    #[test]
    fn files_starts_closed_and_opens_in_the_form_that_fits() {
        assert_eq!(Sidebar::default().mode(), Mode::Hidden);
        for (fits, mode) in [(true, Mode::Dock), (false, Mode::Sheet)] {
            let mut sidebar = Sidebar::default();
            sidebar.settle(fits, false);
            assert_eq!(sidebar.mode(), Mode::Hidden);
            for _ in 0..20 {
                let epoch = sidebar.epoch();
                sidebar.show();
                assert_eq!(sidebar.mode(), mode);
                // Each opening retires presses from the one before it.
                assert!(sidebar.epoch() > epoch);
                sidebar.close();
                assert_eq!(sidebar.mode(), Mode::Hidden);
            }
        }
    }

    #[test]
    fn a_narrower_window_keeps_files_only_while_it_is_in_use() {
        let mut idle = wide();
        idle.show();
        assert!(idle.settle(false, false));
        assert_eq!(idle.mode(), Mode::Hidden);
        assert!(idle.settle(true, false));
        assert_eq!(idle.mode(), Mode::Dock);

        let mut used = wide();
        used.show();
        let epoch = used.epoch();
        assert!(used.settle(false, true));
        assert_eq!(used.mode(), Mode::Sheet);
        assert_ne!(used.epoch(), epoch);
        // However the sheet goes away, a wider window brings back no dock.
        let leave: [fn(&mut Sidebar); 2] =
            [|sidebar| assert!(sidebar.dismiss_sheet()), Sidebar::close];
        for leave in leave {
            let mut used = wide();
            used.show();
            used.settle(false, true);
            leave(&mut used);
            assert_eq!(used.mode(), Mode::Hidden);
            assert!(!used.settle(true, false));
            assert_eq!(used.mode(), Mode::Hidden);
        }
    }

    #[test]
    fn a_dock_keeps_its_width_when_the_last_document_closes() {
        let mut sidebar = wide();
        sidebar.show();
        sidebar.width = 300.;
        // Closing the last tab leaves a dock alone, and it still follows the
        // window. An idle one folds away and returns with the space.
        assert!(!sidebar.dismiss_sheet());
        assert_eq!(sidebar.mode(), Mode::Dock);
        assert!(sidebar.settle(false, false));
        assert_eq!(sidebar.mode(), Mode::Hidden);
        sidebar.settle(true, false);
        assert_eq!((sidebar.mode(), sidebar.width), (Mode::Dock, 300.));
    }

    #[test]
    fn files_work_in_an_empty_window_until_the_first_file_opens() -> io::Result<()> {
        let folder = std::env::temp_dir()
            .canonicalize()?
            .join(format!("pell-empty-window-{}", std::process::id()));
        fs::create_dir(&folder)?;
        fs::write(folder.join("first.txt"), "first")?;
        for resized in [false, true] {
            let mut w = WindowSessions::empty();
            let browser = w.browser_mut();
            assert_eq!(location_parts(browser), LocationRow::Hidden);
            let picker = browser.begin_choice();
            assert!(browser.finish_choice(picker, Some(folder.clone())));
            while let Some(work) = browser.next_work() {
                browser.deliver(work.run());
            }
            assert_eq!(location_parts(browser), LocationRow::Current);

            // Nothing shows Files but its button. Escape hides it from inside.
            let mut sidebar = wide();
            assert_eq!(sidebar.mode(), Mode::Hidden);
            sidebar.show();
            assert_eq!(sidebar.mode(), Mode::Dock);
            let outside = escape(sidebar.covers_narrow(), Focus::Outside);
            assert_eq!(outside, None, "a dock leaves the buttons alone");
            let inside = escape(sidebar.covers_narrow(), Focus::Files);
            assert_eq!(inside, Some(Escape::Close));
            sidebar.close();
            assert_eq!(sidebar.mode(), Mode::Hidden);
            sidebar.show();

            // A narrow window turns a dock in use into a sheet and back.
            if resized {
                assert!(sidebar.settle(false, true));
                assert_eq!(sidebar.mode(), Mode::Sheet);
                assert!(blocked(false, sidebar.covers(), false), "buttons wait");
                let outside = escape(sidebar.covers_narrow(), Focus::Outside);
                assert_eq!(outside, Some(Escape::Close));
                assert!(sidebar.settle(true, true));
                assert_eq!(sidebar.mode(), Mode::Dock);
                sidebar.settle(false, true);
            }

            assert!(w.active().is_none());
            let entry = w.browser().row(0).expect("first.txt").target;
            let work = w.start_listed_open(&entry, true).expect("open");
            let OpenResult::Opened(opened, true) = w.finish_open(work.execute(native())) else {
                panic!("an ordinary open that takes focus")
            };
            w.add(opened.into());
            // The document uncovers itself, and a dock stays beside it.
            sidebar.dismiss_sheet();
            let after = if resized { Mode::Hidden } else { Mode::Dock };
            assert_eq!(sidebar.mode(), after);
            assert_eq!(w.items().count(), 1);
            assert!(w.active().is_some_and(|screen| !screen.dirty()));
        }
        fs::remove_dir_all(folder)
    }

    #[test]
    fn a_sheet_becomes_a_dock_once_and_redraws_retire_nothing() {
        let mut sidebar = Sidebar::default();
        sidebar.show();
        assert_eq!(sidebar.mode(), Mode::Sheet);
        let epoch = sidebar.epoch();
        for focused in [true, false] {
            assert!(!sidebar.settle(false, focused));
            assert_eq!(sidebar.epoch(), epoch);
        }
        assert!(sidebar.settle(true, true));
        assert_eq!((sidebar.mode(), sidebar.epoch()), (Mode::Dock, epoch + 1));
        assert!(!sidebar.settle(true, false));
        // Only a sheet can be dismissed as one.
        assert!(!sidebar.dismiss_sheet());
        assert_eq!((sidebar.mode(), sidebar.epoch()), (Mode::Dock, epoch + 1));
    }

    #[test]
    fn the_folder_on_show_is_named_with_or_without_a_way_back() {
        let temporary = std::env::temp_dir()
            .canonicalize()
            .expect("temporary folder");
        let root = temporary.join(format!("pell-location-{}", std::process::id()));
        std::fs::create_dir_all(root.join("1/2/3/4/5/6/7/8/9")).expect("folders");
        let finish = |browser: &mut Browser| {
            while let Some(work) = browser.next_work() {
                browser.deliver(work.run());
            }
        };
        let mut browser = Browser::default();
        assert_eq!(location_parts(&browser), LocationRow::Hidden);
        let picker = browser.begin_choice();
        assert!(browser.finish_choice(picker, Some(root.clone())));
        finish(&mut browser);
        assert_eq!(location_parts(&browser), LocationRow::Current);
        let named = |browser: &Browser| browser.location().expect("location").label;
        assert_eq!(
            Some(named(&browser).as_str()),
            root.file_name().and_then(|name| name.to_str())
        );
        for _ in 0..9 {
            let inner = browser.row(0).expect("inner folder").target;
            assert!(browser.enter(&inner));
            finish(&mut browser);
            assert_eq!(location_parts(&browser), LocationRow::CurrentWithBack);
        }
        for _ in 0..8 {
            assert_eq!(location_parts(&browser), LocationRow::CurrentWithBack);
            assert!(browser.back());
            finish(&mut browser);
        }
        assert_eq!(location_parts(&browser), LocationRow::Current);
        assert_eq!(named(&browser), "1");
        // The picked folder is one visit away, and Back returns from it.
        let picked = browser.places()[0].target;
        assert!(browser.visit_place(&picked));
        assert_eq!(location_parts(&browser), LocationRow::CurrentWithBack);
        std::fs::remove_dir_all(&root).expect("clean up");
    }

    #[test]
    fn a_menu_ends_with_the_surface_it_opened_from() {
        let mut sidebar = wide();
        sidebar.show();
        sidebar.popup = Some(popup::Popup::at_origin());
        // Redraws in the same form keep it.
        assert!(!sidebar.settle(true, true));
        assert!(sidebar.opened_from(SORT));
        assert!(sidebar.settle(false, true));
        assert!(!sidebar.opened_from(SORT));
    }

    #[test]
    fn a_path_copy_ticket_follows_the_listing_and_cannot_clear_a_newer_copy() -> io::Result<()> {
        use pell_views::presentation::sidebar::Destination;

        let root = std::env::temp_dir()
            .canonicalize()?
            .join(format!("pell-copy-ticket-{}", std::process::id()));
        fs::create_dir(&root)?;
        fs::create_dir(root.join("Harbor"))?;
        let file = root.join("Harbor/Tides.md");
        fs::write(&file, "")?;
        let mut browser = Browser::default();
        let picker = browser.begin_choice();
        assert!(browser.finish_choice(picker, Some(root.clone())));
        let finish = |browser: &mut Browser| {
            while let Some(work) = browser.next_work() {
                browser.deliver(work.run());
            }
        };
        finish(&mut browser);
        let harbor = browser.row(0).expect("folder").target;
        assert!(browser.enter(&harbor));
        finish(&mut browser);
        let entry = browser.row(0).expect("file").target;
        let target = browser
            .path_target(Destination::Entry(entry))
            .expect("file path");
        let current = browser
            .path_target(Destination::Current)
            .expect("location path");
        let mut sidebar = wide();
        sidebar.show();
        let begin = |sidebar: &mut Sidebar, target| {
            let feedback = sidebar.begin_path_feedback();
            sidebar
                .begin_path_copy(target, feedback)
                .expect("copy slot")
        };

        sidebar.show_popup(popup::Popup::at_origin());
        let filtering = begin(&mut sidebar, target);
        sidebar.retire_popup();
        assert!(
            filtering.upgrade().is_some(),
            "dismissing the menu keeps the copy"
        );
        browser.set_filter("elsewhere");
        sidebar.retire_stale_path_copy(&browser);
        assert!(
            filtering.upgrade().is_none(),
            "a pending filter retires the row ticket"
        );
        finish(&mut browser);
        browser.set_filter("");

        let removed = begin(&mut sidebar, target);
        fs::remove_file(file)?;
        browser.refresh();
        finish(&mut browser);
        sidebar.retire_stale_path_copy(&browser);
        assert!(removed.upgrade().is_none(), "refresh removed the row");

        let previous_visit = begin(&mut sidebar, current);
        assert!(browser.back());
        sidebar.retire_stale_path_copy(&browser);
        assert!(previous_visit.upgrade().is_none(), "Back retired the visit");
        let here = browser
            .path_target(Destination::Current)
            .expect("new location path");
        let newest = begin(&mut sidebar, here);
        assert!(!sidebar.finish_path_copy(&previous_visit, &browser));
        assert!(
            newest.upgrade().is_some(),
            "an old reply leaves the new slot alone"
        );

        let busy = sidebar.begin_path_feedback();
        assert!(sidebar.begin_path_copy(here, busy).is_none());
        sidebar.warn_path(text::PATH_COPY_FAILED.into());
        assert!(
            !sidebar.finish_path_copy(&newest, &browser),
            "a newer warning wins"
        );
        assert!(sidebar.path_warning.is_some());
        assert!(
            sidebar.path_copy.is_none(),
            "the matching completion frees its slot"
        );
        fs::remove_dir_all(root)
    }

    #[test]
    fn show_uses_the_exact_platform_shortcut() {
        let mac = cfg!(target_os = "macos");
        for (key, expected) in [
            ("shift-cmd-j", mac),
            ("ctrl-shift-j", !mac),
            ("cmd-j", false),
            ("ctrl-j", false),
            ("alt-shift-cmd-j", false),
            ("ctrl-alt-shift-j", false),
            ("ctrl-shift-cmd-j", false),
        ] {
            assert_eq!(
                show_shortcut(&Keystroke::parse(key).expect("key")),
                expected,
                "{key}"
            );
        }
    }

    #[test]
    fn show_offer_requires_the_same_document_and_exact_path_after_focus_returns() {
        let mut sessions = WindowSessions::empty();
        let document = sessions.add(Screen::Example(Presenter::untitled()));
        let offer = ShowOffer {
            document,
            path: "Maps/Tide.md".into(),
        };
        assert!(offer.matches(document, Path::new("Maps/Tide.md")));
        let other = sessions.add(Screen::Example(Presenter::untitled()));
        assert!(!offer.matches(other, Path::new("Maps/Tide.md")));
        assert!(!offer.matches(document, Path::new("Bay/Tide.md")));
        assert!(!offer.matches(document, Path::new("Maps/./Tide.md")));
    }

    #[test]
    fn the_show_line_names_what_is_in_the_way_and_offers_only_that() -> io::Result<()> {
        let folder = std::env::temp_dir()
            .canonicalize()?
            .join(format!("pell-show-line-{}", std::process::id()));
        fs::create_dir(&folder)?;
        fs::create_dir(folder.join("Maps"))?;
        fs::File::create_new(folder.join("Harbor.md"))?;
        let picked = folder.file_name().expect("name").to_string_lossy();
        let line = |browser: &Browser| ShowLine::new(browser.show_state(), "Harbor.md", browser);
        let action = |line: &ShowLine| line.action.as_ref().map(|(_, label)| label.to_string());
        let path = folder.join("Harbor.md");
        let mut browser = Browser::default();
        let picker = browser.begin_choice();
        assert!(browser.finish_choice(picker, Some(folder.clone())));
        deliver_all(&mut browser);

        // A row that is there needs no words.
        browser.show(&path);
        assert!(matches!(browser.show_state(), ShowState::Listed(_)));
        assert_eq!(line(&browser), None);

        browser.set_filter("maps");
        deliver_all(&mut browser);
        browser.show(&path);
        let hidden = line(&browser).expect("the search hides it");
        assert_eq!(&*hidden.text, "The search hides Harbor.md");
        assert_eq!(action(&hidden).as_deref(), Some("Clear search"));
        browser.set_filter("");
        deliver_all(&mut browser);
        assert_eq!(line(&browser), None, "another search ends the request");

        let maps = browser
            .rows(0..browser.count())
            .find(|row| row.label == "Maps")
            .expect("Maps")
            .target;
        assert!(browser.enter(&maps));
        deliver_all(&mut browser);
        browser.show(&path);
        let outside = line(&browser).expect("another folder is on show");
        assert_eq!(&*outside.text, "Harbor.md is outside Maps");
        let browse = format!("Browse {picked}");
        assert_eq!(action(&outside), Some(browse));
        let mut prompt = Showing::new(showing().document, path.clone());
        assert!(prompt.say(Some(outside.clone())).is_none());
        checked_refresh(&mut browser);
        assert!(prompt.resume_after_refresh(&mut browser));
        deliver_all(&mut browser);
        assert_eq!(line(&browser).as_ref(), Some(&outside));
        let (token, _) = outside.action.expect("a request");
        assert!(browser.continue_show(token));
        deliver_all(&mut browser);
        assert!(matches!(browser.show_state(), ShowState::Listed(_)));

        fs::remove_file(&path)?;
        browser.refresh();
        browser.show(&path);
        deliver_all(&mut browser);
        let missing = line(&browser).expect("it left the folder");
        let expected = format!("Harbor.md is not listed in {picked} now.");
        assert_eq!((&*missing.text, missing.action), (expected.as_str(), None));
        assert_eq!(
            text::show_failed("Field notes"),
            "Pell cannot list Field notes now."
        );
        drop(browser);
        fs::remove_dir(folder.join("Maps"))?;
        fs::remove_dir(folder)
    }

    fn showing() -> Showing {
        let document = WindowSessions::new(Screen::Example(Presenter::untitled()))
            .active_id()
            .expect("a document");
        Showing::new(document, "Harbor.md".into())
    }

    fn checked_refresh(browser: &mut Browser) {
        let mut sessions = WindowSessions::empty();
        *sessions.browser_mut() = std::mem::take(browser);
        let options = sessions.capture_options(1).expect("folder menu");
        sessions
            .refresh_folder(
                options.refresh,
                1,
                Some(pell_views::window::HostInput::Idle),
            )
            .expect("checked refresh");
        *browser = std::mem::take(sessions.browser_mut());
    }

    fn deliver_all(browser: &mut Browser) {
        while let Some(work) = browser.next_work() {
            browser.deliver(work.run());
        }
    }

    #[test]
    fn show_leaves_marked_search_text_and_open_menus_alone() {
        let show = if cfg!(target_os = "macos") {
            "shift-cmd-j"
        } else {
            "ctrl-shift-j"
        };
        let show = Keystroke::parse(show).expect("key");
        assert!(show_requested(&show, false, false));
        assert!(!show_requested(&show, false, true), "marked text");
        assert!(!show_requested(&show, true, false), "an open menu");
        let other = Keystroke::parse("j").expect("key");
        assert!(!show_requested(&other, false, false));
    }

    #[test]
    fn only_a_current_focused_sort_press_can_suspend_show_before_mount() {
        let mut sidebar = wide();
        sidebar.show();
        let epoch = sidebar.epoch();
        let press = Some(modal::Target::Sidebar(epoch, SORT));
        assert_eq!(sidebar.show_focus(None, false, true), ShowFocus::Follow);
        assert_eq!(sidebar.show_focus(press, true, false), ShowFocus::Suspended);
        // Release outside the button clears the press even if Sort keeps focus.
        assert_eq!(sidebar.show_focus(None, true, false), ShowFocus::Lost);
        assert_eq!(sidebar.show_focus(press, false, false), ShowFocus::Lost);
        assert_eq!(sidebar.show_focus(press, false, true), ShowFocus::Lost);
        let other = Some(modal::Target::Sidebar(epoch, BROWSE));
        assert_eq!(sidebar.show_focus(other, true, false), ShowFocus::Lost);
        sidebar.close();
        sidebar.show();
        assert_eq!(sidebar.show_focus(press, true, false), ShowFocus::Lost);
        assert_eq!(sidebar.show_focus(None, false, false), ShowFocus::Lost);
    }

    #[test]
    fn refresh_keeps_show_and_only_a_report_has_a_time_limit() -> io::Result<()> {
        let folder = std::env::temp_dir()
            .canonicalize()?
            .join(format!("pell-show-refresh-{}", std::process::id()));
        fs::create_dir(&folder)?;
        fs::create_dir(folder.join("Maps"))?;
        fs::File::create_new(folder.join("Harbor.md"))?;
        fs::File::create_new(folder.join("Maps/Tide.md"))?;
        let line = |browser: &Browser| ShowLine::new(browser.show_state(), "Harbor.md", browser);
        let mut browser = Browser::default();
        let picker = browser.begin_choice();
        assert!(browser.finish_choice(picker, Some(folder.clone())));
        deliver_all(&mut browser);

        // An answer already in flight cannot satisfy a new listing.
        let mut request = Showing::new(showing().document, folder.join("Maps/Tide.md"));
        browser.show(&request.path);
        assert_eq!(*browser.show_state(), ShowState::Waiting);
        assert!(request.say(line(&browser)).is_none());
        let old = browser.next_work().expect("child listing").run();
        checked_refresh(&mut browser);
        assert!(request.resume_after_refresh(&mut browser));
        browser.deliver(old);
        assert_eq!(*browser.show_state(), ShowState::Waiting);
        deliver_all(&mut browser);
        assert!(matches!(browser.show_state(), ShowState::Listed(_)));

        // While it asks. The same answer still counts afterwards.
        let mut request = Showing::new(request.document, folder.join("Harbor.md"));
        browser.set_filter("maps");
        deliver_all(&mut browser);
        browser.show(&folder.join("Harbor.md"));
        assert!(request.say(line(&browser)).is_none(), "no time limit");
        assert!(request.asks() && !request.reports());
        let asked = browser.show_state().clone();
        let prompt = request.line.clone();
        let mut sidebar = wide();
        sidebar.show();
        let press = Some(modal::Target::Sidebar(sidebar.epoch(), SORT));
        browser.refresh();
        let reply = browser.next_work().expect("intervening listing").run();
        // Render after mouse-down, then delivery before the click. Neither
        // should retire the prompt or give the line back its focus.
        assert_eq!(sidebar.show_focus(press, true, false), ShowFocus::Suspended);
        assert!(browser.deliver(reply));
        assert_eq!(sidebar.show_focus(press, true, false), ShowFocus::Suspended);
        sidebar.show_popup(popup::Popup::at_origin());
        assert_eq!(sidebar.show_focus(None, false, true), ShowFocus::Suspended);
        assert_eq!(sidebar.show_focus(None, false, false), ShowFocus::Lost);
        checked_refresh(&mut browser);
        sidebar.retire_popup();
        assert!(request.resume_after_refresh(&mut browser));
        deliver_all(&mut browser);
        assert_eq!(*browser.show_state(), asked);
        assert_eq!(request.line, prompt);
        assert_eq!(line(&browser), prompt);
        browser.set_filter("");
        deliver_all(&mut browser);

        // A report leaves by itself, or with any key.
        fs::remove_file(folder.join("Harbor.md"))?;
        browser.refresh();
        browser.show(&folder.join("Harbor.md"));
        deliver_all(&mut browser);
        assert!(matches!(browser.show_state(), ShowState::Missing(_)));
        let first = request.say(line(&browser)).expect("a time limit");
        assert!(request.reports() && request.expires(&first));
        assert_eq!(REPORT_TIME, Duration::from_secs(6));
        checked_refresh(&mut browser);
        assert!(!request.resume_after_refresh(&mut browser));
        deliver_all(&mut browser);
        // A timer that outlives its line ends neither the next one nor a new request.
        let second = request.say(line(&browser)).expect("a time limit");
        assert!(!request.expires(&first) && request.expires(&second));
        assert!(request.say(None).is_none());
        assert!(!request.expires(&second));
        assert!(!showing().expires(&second));
        fs::remove_file(folder.join("Maps/Tide.md"))?;
        drop(browser);
        fs::remove_dir(folder.join("Maps"))?;
        fs::remove_dir(folder)
    }

    #[test]
    fn a_late_listing_leaves_the_row_chosen_after_show_ended() -> io::Result<()> {
        let folder = std::env::temp_dir()
            .canonicalize()?
            .join(format!("pell-show-late-{}", std::process::id()));
        fs::create_dir(&folder)?;
        fs::create_dir(folder.join("Maps"))?;
        fs::File::create_new(folder.join("Maps/Tide.md"))?;
        fs::File::create_new(folder.join("Harbor.md"))?;
        let mut browser = Browser::default();
        let picker = browser.begin_choice();
        assert!(browser.finish_choice(picker, Some(folder.clone())));
        deliver_all(&mut browser);
        browser.show(&folder.join("Maps/Tide.md"));
        assert_eq!(*browser.show_state(), ShowState::Waiting);

        // Assistive technology moves to another row and the tree keeps the focus.
        browser.cancel_show();
        let harbor = browser
            .rows(0..browser.count())
            .find(|row| row.label == "Harbor.md")
            .expect("Harbor.md")
            .target;
        assert!(browser.focus(&harbor));
        deliver_all(&mut browser);
        assert_eq!(*browser.show_state(), ShowState::Idle);
        let row = browser.focused_row().and_then(|row| browser.row(row));
        assert_eq!(row.map(|row| row.target), Some(harbor));
        fs::remove_file(folder.join("Harbor.md"))?;
        fs::remove_file(folder.join("Maps/Tide.md"))?;
        drop(browser);
        fs::remove_dir(folder.join("Maps"))?;
        fs::remove_dir(folder)
    }

    #[test]
    fn hiding_files_or_leaving_the_window_ends_show() {
        let mut sidebar = wide();
        sidebar.show();
        sidebar.showing = Some(showing());
        sidebar.close();
        assert!(sidebar.showing.is_none());
        sidebar.show();
        sidebar.showing = Some(showing());
        sidebar.deactivate_files();
        assert!(sidebar.showing.is_none());
    }

    #[test]
    fn an_open_menu_takes_input_from_every_other_control() {
        let mut sidebar = wide();
        sidebar.show();
        let epoch = sidebar.epoch();
        assert_eq!(
            [
                BACK, BROWSE, CLEAR, SORT, CHOOSE, LINE, SPLITTER, FIRST_ITEM
            ],
            [0, 1, 2, 3, 4, 5, 6, 7]
        );
        let behind = [
            None,
            Some(BACK),
            Some(BROWSE),
            Some(CLEAR),
            Some(SORT),
            Some(CHOOSE),
            Some(LINE),
            Some(SPLITTER),
        ];
        let items = [Some(FIRST_ITEM), Some(FIRST_ITEM + 6)];
        let admitted = |sidebar: &Sidebar, open: bool| {
            for slot in behind {
                assert_eq!(sidebar.admits(epoch, slot), !open, "{slot:?}");
            }
            for slot in items {
                assert_eq!(sidebar.admits(epoch, slot), open, "{slot:?}");
            }
        };
        admitted(&sidebar, false);
        sidebar.popup = Some(popup::Popup::at_origin());
        admitted(&sidebar, true);
        // Another document retires the menu but keeps the dock.
        sidebar.retire_popup();
        assert_eq!(sidebar.mode(), Mode::Dock);
        admitted(&sidebar, false);
        // A press from before the dock closed reaches neither.
        sidebar.close();
        sidebar.show();
        sidebar.popup = Some(popup::Popup::at_origin());
        for slot in behind.into_iter().chain(items) {
            assert!(!sidebar.admits(epoch, slot));
        }
    }

    #[test]
    fn a_reopened_menu_refuses_input_from_the_previous_menu() {
        let mut sidebar = wide();
        sidebar.show();
        sidebar.show_popup(popup::Popup::at_origin());
        let epoch = sidebar.epoch();
        assert!(sidebar.admits(epoch, Some(FIRST_ITEM)));
        sidebar.retire_popup();
        sidebar.show_popup(popup::Popup::at_origin());
        assert!(!sidebar.admits(epoch, Some(FIRST_ITEM)));
        assert!(sidebar.admits(sidebar.epoch(), Some(FIRST_ITEM)));
    }

    #[test]
    fn escape_clears_the_search_and_closes_files_from_the_rest() {
        for narrow in [false, true] {
            assert_eq!(escape(narrow, Focus::Search), Some(Escape::Clear));
            assert_eq!(escape(narrow, Focus::Files), Some(Escape::Close));
        }
        // From the header it closes a sheet, but not the wide full sidebar.
        assert_eq!(escape(true, Focus::Outside), Some(Escape::Close));
        assert_eq!(escape(false, Focus::Outside), None);
    }

    #[test]
    fn only_a_narrow_cover_closes_from_outside() {
        for (fits, full, covers, narrow) in [
            (true, false, false, false),
            (true, true, true, false),
            (false, false, true, true),
            (false, true, true, true),
        ] {
            let mut sidebar = Sidebar::default();
            sidebar.settle(fits, false);
            assert!(!sidebar.covers_narrow());
            sidebar.show();
            if full {
                sidebar.toggle_full();
            }
            assert_eq!(sidebar.covers(), covers);
            assert_eq!(sidebar.covers_narrow(), narrow);
        }
    }

    #[test]
    fn covering_the_document_leaves_the_header_usable() {
        for header in [false, true] {
            assert!(!blocked(false, false, header));
            // A menu holds everything, whether or not Files is beneath it.
            assert!(blocked(true, false, header) && blocked(true, true, header));
        }
        assert!(blocked(false, true, false));
        assert!(!blocked(false, true, true));
    }

    #[test]
    fn full_covers_the_document_and_restores_the_form_that_fits() {
        for (fits, usual) in [(true, Mode::Dock), (false, Mode::Sheet)] {
            let mut sidebar = Sidebar {
                width: 300.,
                ..Sidebar::default()
            };
            sidebar.settle(fits, false);
            // Nothing to fill while Files is hidden.
            sidebar.toggle_full();
            assert_eq!(sidebar.mode(), Mode::Hidden);
            sidebar.show();
            assert_eq!(sidebar.mode(), usual);

            sidebar.popup = Some(popup::Popup::at_origin());
            let epoch = sidebar.epoch();
            sidebar.toggle_full();
            assert_eq!(sidebar.mode(), Mode::Full);
            assert!(sidebar.covers());
            // Presses and the menu belong to the form they began on.
            assert!(!sidebar.opened_from(SORT) && sidebar.epoch() != epoch);
            // Redraws change nothing.
            let epoch = sidebar.epoch();
            assert!(!sidebar.settle(fits, true) && !sidebar.settle(fits, false));
            assert_eq!(sidebar.epoch(), epoch);

            sidebar.toggle_full();
            assert_eq!((sidebar.mode(), sidebar.width), (usual, 300.));
            assert_ne!(sidebar.epoch(), epoch);
        }
    }

    #[test]
    fn full_survives_a_resize_and_restores_to_the_new_form() {
        for focused in [false, true] {
            let mut sidebar = wide();
            sidebar.show();
            sidebar.toggle_full();
            for (fits, usual) in [(false, Mode::Sheet), (true, Mode::Dock)] {
                // The same surface stays, so nothing it holds is retired.
                let epoch = sidebar.epoch();
                assert!(!sidebar.settle(fits, focused));
                assert_eq!((sidebar.mode(), sidebar.epoch()), (Mode::Full, epoch));
                sidebar.toggle_full();
                assert_eq!(sidebar.mode(), usual);
                sidebar.toggle_full();
            }
            // One that began as a sheet restores to a dock as well.
            let mut sidebar = Sidebar::default();
            sidebar.show();
            sidebar.toggle_full();
            sidebar.settle(true, focused);
            sidebar.toggle_full();
            assert_eq!(sidebar.mode(), Mode::Dock);
        }
    }

    #[test]
    fn leaving_full_for_a_document_keeps_the_dock_and_closing_does_not() {
        let full = |fits| {
            let mut sidebar = Sidebar::default();
            sidebar.settle(fits, false);
            sidebar.show();
            sidebar.toggle_full();
            sidebar
        };
        // A document, decision or picker takes over.
        for (fits, after) in [(true, Mode::Dock), (false, Mode::Hidden)] {
            let mut sidebar = full(fits);
            assert!(sidebar.dismiss_sheet());
            assert_eq!(sidebar.mode(), after);
        }
        // Escape and the Files button close Files. It opens at its usual width
        // afterwards.
        for (fits, usual) in [(true, Mode::Dock), (false, Mode::Sheet)] {
            let mut sidebar = full(fits);
            sidebar.close();
            assert_eq!(sidebar.mode(), Mode::Hidden);
            sidebar.show();
            assert_eq!(sidebar.mode(), usual);
        }
        // One that a narrow window closed stays closed in a wide one.
        let mut sidebar = full(true);
        sidebar.settle(false, true);
        assert!(sidebar.dismiss_sheet());
        assert!(!sidebar.settle(true, false));
        assert_eq!(sidebar.mode(), Mode::Hidden);
    }

    #[test]
    fn full_moves_neither_the_document_nor_its_messages_out_of_reach() {
        for client in [430., 734., 735., 1080.] {
            let view = gpui::size(px(client), px(720.));
            let mut sidebar = Sidebar::default();
            let fits = sidebar.place(view, px(0.)).docked;
            sidebar.settle(fits, false);
            sidebar.show();
            let usual = sidebar.place(view, px(0.));
            let pane = sidebar.pane(&usual);
            sidebar.toggle_full();
            let place = sidebar.place(view, px(0.));
            assert_eq!(place, usual.full());
            assert_eq!(sidebar.pane(&place), pane);
            // No room is left beside it, so messages are listed inside.
            assert!(!notices_beside(&place));
        }
    }

    #[test]
    fn only_a_sheet_or_a_lost_control_sends_focus_to_the_search() {
        // A dock without focus leaves the editor alone.
        assert!(!takes_lost_focus(false, false, false, true));
        // Its own focused button went away, so the search takes over.
        assert!(takes_lost_focus(false, true, false, true));
        // The whole surface left the window. Its search cannot hold focus.
        assert!(!takes_lost_focus(false, true, false, false));
        for owned in [false, true] {
            assert!(takes_lost_focus(true, owned, false, true));
        }
        // The header still has a control for what was focused there.
        assert!(!takes_lost_focus(true, false, true, true));
    }

    #[test]
    fn only_a_dock_moves_the_document_pane() {
        let full = |client| Bounds {
            start: 0.,
            end: client,
        };
        let mut sidebar = Sidebar::default();
        for (client, start) in [(734., None), (735., Some(260.)), (1080., Some(260.))] {
            let place = sidebar.place(gpui::size(px(client), px(720.)), px(0.));
            let fits = place.docked;
            assert_eq!(fits, start.is_some());
            sidebar.close();
            sidebar.settle(fits, false);
            assert_eq!(sidebar.pane(&place), full(client));
            sidebar.show();
            let expected = Bounds {
                start: start.unwrap_or_default(),
                end: client,
            };
            assert_eq!(sidebar.pane(&place), expected);
            if fits {
                assert_eq!(place.panel.right(), expected.start);
            }
        }
    }

    #[test]
    fn messages_move_into_a_sheet_that_leaves_no_room_beside_it() {
        use pell_design::placement::panels::MAX_WIDTH;
        for (client, saved, beside) in [
            (430., DEFAULT_WIDTH, true),
            (430., 284., true),
            (430., 285., false),
            (430., MAX_WIDTH, false),
            (565., MAX_WIDTH, false),
            (566., MAX_WIDTH, true),
            (734., MAX_WIDTH, true),
        ] {
            let sidebar = Sidebar {
                width: saved,
                ..Sidebar::default()
            };
            let place = sidebar.place(gpui::size(px(client), px(390.)), px(48.));
            assert!(!place.docked);
            assert_eq!(notices_beside(&place), beside, "{client} {saved}");
            // Either place gives a message more room than the smallest lane.
            let lane = if beside {
                client - place.panel.right()
            } else {
                place.panel.width - 2. * PANEL_PADDING
            };
            assert!(lane >= NOTICE_LANE);
        }
    }

    /// A saved note that another program changed, after Save and Cancel.
    fn conflicted(path: &Path) -> io::Result<(WindowSessions, FileLifecycle)> {
        fs::write(path, "original")?;
        let Some(Opened::Editable(p)) = native().open(path.to_owned()) else {
            panic!("expected an editable note")
        };
        let mut w = WindowSessions::new(Screen::Example(p));
        type_text(&mut w, "first ");
        fs::write(path, "outside")?;
        let mut flow = FileLifecycle::default();
        flow.open_menu();
        let job = flow.start_save(w.file_source()).expect("save");
        let done = flow.deliver_document(job.execute(native()), editor(&mut w));
        assert!(matches!(done, Some(FileCompletion::Failed)));
        assert!(flow.review().is_some());
        flow.dismiss();
        Ok((w, flow))
    }

    fn native() -> Files {
        Files::native(&[])
    }

    fn editor(w: &mut WindowSessions) -> &mut Presenter {
        let Some(Screen::Example(p)) = w.active_mut() else {
            panic!("editor")
        };
        p
    }

    fn type_text(w: &mut WindowSessions, typed: &str) {
        let p = editor(w);
        let input = p.source_input().expect("source");
        p.insert_source(&input, None, typed).expect("typed");
    }

    /// The disk warnings a surface would show for the active tab, in full.
    fn warnings(w: &mut WindowSessions) -> Vec<String> {
        messages(Messages {
            disk_warning: editor(w).disk_warning(),
            hold: Some(text::SAVE_BUSY),
            progress: Some((Icon::Loading, text::OPENING)),
            ..Messages::default()
        })
        .filter(|message| message.id == "disk-warning")
        .map(|message| message.text.to_string())
        .collect()
    }

    #[test]
    fn a_conflict_warning_stays_with_its_tab_until_a_save_succeeds() -> io::Result<()> {
        let folder = std::env::temp_dir()
            .canonicalize()?
            .join(format!("pell-warning-{}", std::process::id()));
        fs::create_dir(&folder)?;
        let path = folder.join("note");
        let (mut w, mut flow) = conflicted(&path)?;
        let id = w.active_id().expect("the note");
        let once = [text::DISK_CHANGED];

        type_text(&mut w, "second ");
        assert_eq!(warnings(&mut w), once);
        // File repeats it once, also while another state comes first.
        let p = editor(&mut w);
        for state in [p.save_status(), text::SAVING] {
            let description = files::file_description(state, p.disk_warning(), p.destination());
            assert_eq!(description.matches(text::DISK_CHANGED).count(), 1);
        }

        flow.open_menu();
        assert_eq!(warnings(&mut w), once);
        flow.dismiss();
        assert_eq!(warnings(&mut w), once);

        w.add(Screen::Example(Presenter::untitled()));
        assert!(w.active_id() != Some(id) && warnings(&mut w).is_empty());
        assert!(w.activate(id));
        assert_eq!(warnings(&mut w), once);

        let fresh = folder.join("fresh");
        let draft = editor(&mut w).draft().expect("draft").text().to_owned();
        flow.open_menu();
        let picker = flow
            .start_picker(FileKind::SaveAs, w.file_source())
            .expect("Save As");
        let Some(PickerCompletion::Job(job)) =
            flow.picked(picker, w.file_source(), Ok::<_, ()>(Some(fresh.clone())))
        else {
            panic!("chosen name")
        };
        let done = flow.deliver_document(job.execute(native()), editor(&mut w));
        assert!(matches!(done, Some(FileCompletion::Saved)));
        assert!(warnings(&mut w).is_empty());
        assert_eq!(fs::read_to_string(&fresh)?, draft);
        assert_eq!(fs::read_to_string(&path)?, "outside");
        // The note holds its file open.
        drop((w, flow));
        fs::remove_dir_all(folder)
    }

    #[test]
    fn a_warning_has_one_readable_place_in_every_window_form() {
        use crate::{chrome::Chrome, frame::notices_top};
        use pell_design::placement::panels::MAX_WIDTH;
        use pell_platform::Caption;

        // Full screen hides the native buttons, which leaves the system caption.
        // On Windows that also moves File into More.
        let captions = [
            Caption::System,
            Caption::TrafficLights,
            Caption::Overlay {
                right: px(138.5),
                height: px(32.),
            },
        ];
        let mut seen = Vec::new();
        for (client, height) in [(430., 390.), (734., 390.), (1080., 720.)] {
            for caption in captions {
                let depth = Chrome::layout(caption, px(client)).depth;
                let top: f32 = notices_top(depth).into();
                assert!(top >= f32::from(depth) && top + 2. * 16. < height);
                for width in [DEFAULT_WIDTH, MAX_WIDTH] {
                    let mut sidebar = Sidebar {
                        width,
                        ..Sidebar::default()
                    };
                    let view = gpui::size(px(client), px(height));
                    sidebar.settle(sidebar.place(view, depth).docked, false);
                    let mut check = |sidebar: &Sidebar| {
                        let place = sidebar.place(view, depth);
                        let shown = NoticePlace::new(sidebar, &place);
                        let lane = match shown {
                            NoticePlace::Document => {
                                assert!(!sidebar.covers());
                                sidebar.pane(&place).width()
                            }
                            NoticePlace::BesideSheet => {
                                assert_eq!(sidebar.mode(), Mode::Sheet);
                                client - place.panel.right()
                            }
                            NoticePlace::InSheet => {
                                assert!(sidebar.covers());
                                place.panel.width - 2. * PANEL_PADDING
                            }
                        };
                        assert!(lane >= NOTICE_LANE, "{client} {width} {shown:?} {lane}");
                        seen.push((sidebar.mode(), shown));
                    };
                    check(&sidebar);
                    sidebar.show();
                    check(&sidebar);
                    sidebar.toggle_full();
                    check(&sidebar);
                    sidebar.close();
                    check(&sidebar);
                }
            }
        }
        for form in [
            (Mode::Hidden, NoticePlace::Document),
            (Mode::Dock, NoticePlace::Document),
            (Mode::Sheet, NoticePlace::BesideSheet),
            (Mode::Sheet, NoticePlace::InSheet),
            (Mode::Full, NoticePlace::InSheet),
        ] {
            assert!(seen.contains(&form), "{form:?}");
        }
        assert!(!seen.contains(&(Mode::Full, NoticePlace::BesideSheet)));
    }

    #[test]
    fn browsing_through_toggles_and_resizes_leaves_it_unchanged() {
        let mut presenter = Presenter::untitled();
        let input = presenter.source_input().expect("input");
        presenter.replace_source(&input, "one\ntwo").expect("edit");
        let input = presenter.source_input().expect("edited input");
        let caret = Selection::caret(Anchor {
            byte: 1,
            affinity: Affinity::After,
        });
        presenter.select_source(&input, caret).expect("caret");
        let mut sessions = WindowSessions::new(Screen::Example(presenter));
        let state = |sessions: &WindowSessions| {
            let Some(Screen::Example(presenter)) = sessions.active() else {
                panic!("editor")
            };
            let input = presenter.source_input().expect("input");
            let capture = presenter.source_capture().expect("capture");
            (
                input.text.clone(),
                capture.selection(),
                sessions.active().is_some_and(Screen::dirty),
            )
        };
        let before = state(&sessions);
        let mut sidebar = Sidebar::default();
        for step in 0..20 {
            sidebar.settle(step % 3 != 0, step % 2 == 0);
            sidebar.show();
            let browser = sessions.browser_mut();
            browser.set_filter(if step % 2 == 0 { "one" } else { "" });
            browser.refresh();
            sidebar.close();
            assert_eq!(state(&sessions), before);
        }
    }
}
