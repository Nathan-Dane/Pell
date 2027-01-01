//! Desktop tabs own independent presenters, undo histories and viewports.
//! Only the mounted document receives native input. Saves follow their owner.
use super::{
    ButtonKind, ControlId, HeaderControls, Host, Palette, Screen, button, editor,
    files::{ActionReveal, Notices, retire_press, reveal_action},
    frame,
    icon::{Icon, IconSize, icon, lead, pointer_hint, side, text_icon},
    modal::{self, filename::fit_middle},
    surfaces,
};
use gpui::{
    Context, Div, FocusHandle, FontWeight, KeyDownEvent, Pixels, Render, Role, ScrollHandle, Size,
    Stateful, WeakEntity, Window, div, prelude::*, px,
};
use pell_design::{
    appearance::{ICON_SIZES, SurfaceRole},
    placement::{COMPACT_WIDTH, panels::Bounds, shell as header_layout, tabs::Fit},
};
#[cfg(test)]
use pell_views::operations::{FileKind, PickerCompletion};
use pell_views::{
    CloseStep,
    commands::{Command, Home, Pending, offers},
    file_type::FileType,
    operations::{Continuation, FileCommand, FileCompletion, FileMenu, OpenId},
    presentation::{
        CloseRequest, Intent,
        files::{FileDetails, Opened, labels as text},
        shell::{self, Tab, graphemes},
    },
    tool::Tool,
    window::WindowSessions,
};
use std::{
    cell::Cell,
    collections::HashMap,
    path::{MAIN_SEPARATOR, Path, PathBuf},
    rc::Rc,
};
use tab_list::Section;

mod details;
mod find;
#[cfg(feature = "native-checks")]
pub(super) use find::{find_grid_input, find_source_input};
mod outline;
mod overview;
mod reorder;
mod styles;
pub(super) mod tab_list;

/// Window state that belongs to one tab. The mounted tab's copy lives in `Host`.
#[derive(Default)]
struct NativeState {
    viewport: editor::SavedViewport,
    rebuild: crate::content::table::Rebuild,
    scroll: ScrollHandle,
    byte_metrics: crate::content::ByteMetrics,
    attention: frame::status::Attention,
}

impl NativeState {
    fn exchange(
        &mut self,
        scroll: &mut ScrollHandle,
        byte_metrics: &mut crate::content::ByteMetrics,
        attention: &mut frame::status::Attention,
        viewport: impl FnOnce(&mut editor::SavedViewport),
    ) {
        std::mem::swap(&mut self.scroll, scroll);
        std::mem::swap(&mut self.byte_metrics, byte_metrics);
        std::mem::swap(&mut self.attention, attention);
        viewport(&mut self.viewport);
    }
}

#[derive(Default)]
pub(super) struct Tabs {
    pub(super) checking: Option<super::close::Checking>,
    /// From admission through the first poll, including synchronous Ready.
    pub(super) starting_close: Option<super::close::StartingClose>,
    styles: styles::State,
    pub(super) byte_metrics: crate::content::ByteMetrics,
    pub(super) attention: frame::status::Attention,
    /// Native state of every inactive tab. `WindowSessions` alone owns their order.
    parked: HashMap<OpenId, NativeState>,
    recent: Vec<PathBuf>,
    epoch: u64,
    pub menu: Option<Menu>,
    /// The list in the menu that is showing one.
    list: Option<tab_list::TabList>,
    slots: tab_list::Slots,
    /// The header's labels, prepared again only when a document changes.
    seen: shell::OpenState,
    shown: Rc<[TabFace]>,
    /// Focus follows a tab's identity, so it survives a move.
    focus: HashMap<OpenId, FocusHandle>,
    gesture: reorder::Gesture,
    scans: outline::Scans,
    find: find::State,
    /// Where the last moved tab went, for screen readers.
    moved: Option<gpui::SharedString>,
    #[cfg(target_os = "macos")]
    pending_move: Option<(u64, crate::Polite)>,
    /// The painted header, which menus use as their anchor.
    header: Option<header_layout::DocumentHeader>,
    /// The painted document status, local to its pane. Its details open above it.
    pub status: Option<pell_design::placement::LowerBounds>,
    pub pristine: bool,
    pub(super) rechecked: bool,
    pub(super) recheck_focus: bool,
}

impl Tabs {
    pub(super) fn retire_empty_controls(&mut self) {
        self.epoch += 1;
    }

    /// Changes when the mounted document or menu does, which retires presses.
    pub(super) fn epoch(&self) -> u64 {
        self.epoch
    }

    pub fn reset_scroll(&self, id: OpenId) {
        if let Some(native) = self.parked.get(&id) {
            native.scroll.set_offset(Default::default());
            native.byte_metrics.clear();
        }
    }

    fn unpark(&mut self, id: OpenId) -> NativeState {
        self.parked
            .remove(&id)
            .expect("inactive tab keeps its native state")
    }

    fn remember(&mut self, path: &Path) {
        self.recent.retain(|p| p != path);
        self.recent.insert(0, path.to_owned());
        self.recent.truncate(20);
    }
}

#[derive(Clone, Copy)]
pub(super) enum Mount {
    Choose,
    Automatic,
    CancelClose,
}

impl Mount {
    /// Restoring the same tab after Cancel leaves the pending Open's focus claim intact.
    pub(super) fn before_switch(self, sessions: &mut WindowSessions, id: OpenId) {
        if !matches!(self, Self::CancelClose) || sessions.active_id() != Some(id) {
            sessions.yield_focus();
        }
    }

    /// An automatic successor, even the empty window, is not a dismissal.
    pub(super) fn finish(self, notices: &mut Notices) {
        if matches!(self, Self::Choose) {
            notices.replace(None);
        }
    }
}

impl Host {
    fn shell_tabs(&mut self) -> Rc<[TabFace]> {
        let Some(active) = self.sessions.active_id() else {
            return Rc::default();
        };
        if self.tabs.seen.changed(self.sessions.items(), active) {
            let items = self.sessions.items();
            let tabs = shell::tabs(items.map(|(id, screen)| (id, screen.details())), active);
            let screens = self.sessions.items().map(|(_, screen)| screen);
            self.tabs.shown = TabFace::all(tabs.into_iter().zip(screens)).into();
        }
        self.tabs.shown.clone()
    }

    pub(super) fn remember_current(&mut self) {
        if let Some(path) = self.sessions.active().and_then(Screen::path) {
            self.tabs.remember(&path)
        }
    }

    fn mounted(&mut self, reason: Mount, window: &mut Window, cx: &mut Context<Self>) {
        self.opening = None;
        self.end_drag(window, cx);
        self.tabs.epoch += 1;
        self.tabs.record_move(None);
        self.tabs.pristine = false;
        self.modal_press = None;
        self.press = None;
        self.note_focus = None;
        // The document that just opened must not stay behind a sheet.
        self.sidebar.dismiss_sheet();
        self.sidebar.retire_popup();
        // The first document can arrive behind a file picker opened in the
        // empty window. That picker still waits for its answer.
        if !self.file_in_flight() {
            self.file_lifecycle.dismiss();
        }
        self.file_failure = None;
        self.file_notice.mounted(&self.sessions, reason);
        self.tabs.find.rescan(&self.sessions);
        self.drive_find(window, cx);
        self.remember_current();
        self.recheck_file(cx);
        self.focus_screen(window, cx);
        cx.notify();
    }

    pub(super) fn switch_tab(&mut self, id: OpenId, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_check(cx);
        if self.commit_table_input(window, cx) {
            return;
        }
        self.mount_tab(id, Mount::Choose, window, cx);
    }

    pub(super) fn mount_tab(
        &mut self,
        id: OpenId,
        reason: Mount,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sessions.position(id).is_none() || self.file_locked() || self.dialog.is_some() {
            return;
        }
        // One lifecycle cannot show a comparison while it tracks another save.
        if self.file_in_flight() && self.sessions.holds_review(id) {
            self.hold_file_work(cx);
            return;
        }
        reason.before_switch(&mut self.sessions, id);
        if self.sessions.active_id() != Some(id) {
            self.retire_styles(window, cx);
        }
        // Retire input against the outgoing document before it is parked.
        self.end_input(window, cx);
        self.observe_draft_edit(cx);
        let previous = self.sessions.active_id();
        if previous == Some(id) {
            self.sessions.window_returned();
        }
        // Choosing the visible tab leaves a blank first note replaceable.
        let pristine = self.tabs.pristine && previous == Some(id);
        let switched = previous != Some(id) && self.sessions.activate(id);
        self.observe_draft_close(cx);
        if switched {
            self.observe_draft_edit(cx);
            let native = self.tabs.unpark(id);
            let outgoing = self.exchange(native);
            if let Some(previous) = previous {
                self.tabs.parked.insert(previous, outgoing);
            }
        }
        self.mounted(reason, window, cx);
        self.tabs.pristine = pristine;
        if switched && let Some(review) = self.sessions.take_review(id) {
            self.restore_file_review(review, window, cx);
        }
    }

    /// Mount a tab's native state and return the state it displaced.
    fn exchange(&mut self, mut native: NativeState) -> NativeState {
        self.rebuild.unmount(self.table.take());
        std::mem::swap(&mut self.rebuild, &mut native.rebuild);
        native.exchange(
            &mut self.scroll,
            &mut self.tabs.byte_metrics,
            &mut self.tabs.attention,
            |viewport| self.editor.exchange(viewport),
        );
        native
    }

    pub(super) fn add_document(
        &mut self,
        opened: Opened,
        reason: Mount,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.end_input(window, cx);
        let replace = self.tabs.pristine
            && self.sessions.count() == 1
            && self
                .sessions
                .active()
                .is_some_and(|current| !current.needs_confirmation() && current.path().is_none());
        let screen = Screen::from(opened);
        let outgoing = self.exchange(NativeState::default());
        if replace {
            if let Some(owner) = self.sessions.active_id() {
                self.file_notice.remove_save(owner);
            }
            self.sessions.replace_active(screen);
        } else {
            let previous = self.sessions.active_id();
            self.sessions.add(screen);
            // The first tab displaces no document whose state should wait.
            if let Some(previous) = previous {
                self.tabs.parked.insert(previous, outgoing);
            }
        }
        self.restart_drafts(cx);
        self.editor.reset_viewport();
        self.mounted(reason, window, cx);
    }

    /// Add a finished read without moving focus, selection or the viewport.
    /// The caller mounts the first document instead, as nothing else is active.
    pub(super) fn add_background_document(&mut self, opened: Opened) {
        let screen = Screen::from(opened);
        if let Some(path) = screen.path() {
            self.tabs.remember(&path);
        }
        let id = self.sessions.add_background(screen);
        let mut native = NativeState::default();
        native.viewport.follow = true;
        self.tabs.parked.insert(id, native);
    }

    pub(super) fn settle_parked_save(&mut self, owner: OpenId, result: FileCompletion) {
        match result {
            FileCompletion::Saved => {
                if let Some(path) = self
                    .sessions
                    .items()
                    .find(|(id, _)| *id == owner)
                    .and_then(|(_, screen)| screen.path())
                {
                    self.tabs.remember(&path);
                }
            }
            FileCompletion::Failed => {
                // Only an outstanding review needs to retain its lifecycle.
                let _ = self.sessions.take_parked_error(owner);
            }
            // A leave decision keeps its tab mounted. Reads never park here.
            FileCompletion::Proceed(_)
            | FileCompletion::Opened(_)
            | FileCompletion::Activate(_) => {}
        }
        if self.panel.is_some() {
            // Return the open navigation menu to its idle lifecycle.
            self.file_lifecycle.open_menu();
        }
    }

    pub(super) fn finish_desktop_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The outgoing document must still be active when its input retires.
        self.end_input(window, cx);
        match self.sessions.finish_close() {
            CloseStep::Window => {
                self.tabs.find.close_window();
                self.drafts = None;
                pell_platform::close(window);
            }
            CloseStep::Review(id) => {
                self.mount_tab(id, Mount::Automatic, window, cx);
                self.request_leave(Continuation::Close, None, window, cx);
            }
            CloseStep::Removed(_) => {
                self.restart_drafts(cx);
                let Some(id) = self.sessions.active_id() else {
                    self.show_empty_window(window, cx);
                    return;
                };
                // The successor is active. The displaced state was the closed tab's.
                let native = self.tabs.unpark(id);
                drop(self.exchange(native));
                self.mounted(Mount::Automatic, window, cx);
                if let Some(review) = self.sessions.take_review(id) {
                    self.restore_file_review(review, window, cx);
                }
            }
            CloseStep::Changed(id) => {
                self.sessions.end_attempt(&mut self.file_lifecycle);
                self.restart_drafts(cx);
                if self.sessions.active_id() == Some(id) {
                    self.focus_screen(window, cx);
                } else {
                    self.mount_tab(id, Mount::Automatic, window, cx);
                }
                self.file_failure = Some(text::CLOSE_CHANGED);
                self.recheck_file(cx);
                cx.notify();
            }
            CloseStep::Stale => {
                self.sessions.end_attempt(&mut self.file_lifecycle);
                self.restart_drafts(cx);
                self.focus_screen(window, cx);
                self.file_failure = Some(text::CLOSE_CHANGED);
                self.recheck_file(cx);
                cx.notify();
            }
        }
    }

    /// Release what the window still held for its last document, then offer
    /// New. The sidebar keeps its preferences for the next document.
    fn show_empty_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        drop(self.exchange(NativeState::default()));
        self.editor.reset_viewport();
        self.tabs.header = None;
        self.tabs.status = None;
        self.tabs.seen = Default::default();
        self.tabs.shown = Rc::default();
        self.tabs.focus.clear();
        self.disarm_tab_filter();
        self.cancel_key_hints(cx);
        self.end_sidebar_drag(cx);
        self.tab_navigation = window.last_input_was_keyboard();
        self.mounted(Mount::Automatic, window, cx);
    }

    pub(super) fn restore_close_focus(
        &mut self,
        origin: Option<OpenId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = origin {
            self.mount_tab(id, Mount::CancelClose, window, cx);
        } else {
            self.focus_screen(window, cx);
        }
    }

    /// Focus the text or listing itself, so its reading keys work at once.
    /// Without a document, focus New.
    pub(super) fn focus_screen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(screen) = self.sessions.active() else {
            if self.opening.is_some() {
                window.focus(&self.focus, cx);
                return;
            }
            let focus = self.empty_focus(FileCommand::New, cx);
            window.focus(&focus, cx);
            return;
        };
        if self.table_surface().is_some() {
            self.focus_editor(window, cx);
            return;
        }
        match reading_focus(screen) {
            Some(_) if self.sheet_open() => self.focus_editor(window, cx),
            Some(listing) => window.focus(self.button_focus(listing, cx), cx),
            None => self.focus_editor(window, cx),
        }
    }

    pub(super) fn close_from_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.activate_desktop(Action::Close, window, cx);
    }

    pub(super) fn start_command(
        &mut self,
        command: FileCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.activate_desktop(Action::Command(command), window, cx);
    }

    fn close_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.checking_close(cx) {
            return;
        }
        if self.commit_before_close(window, cx) {
            return;
        }
        match CloseRoute::new(self.window_empty(), || self.hold_file_work(cx)) {
            CloseRoute::Window => {
                self.close_window(window, cx);
                return;
            }
            CloseRoute::Held => {
                self.sessions.yield_focus();
                return;
            }
            CloseRoute::Tab => self.sessions.yield_focus(),
        }
        self.leave_sheet(window, cx);
        self.start_close_check(pell_views::operations::CloseScope::Tab, window, cx);
    }
}

/// What Close tab does now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CloseRoute {
    Tab,
    /// Pending file work keeps the tab and explains why.
    Held,
    /// No tab is left. Like the native button, this cancels pending Opens.
    Window,
}

impl CloseRoute {
    fn new(empty: bool, hold: impl FnOnce() -> bool) -> Self {
        if empty {
            Self::Window
        } else if hold() {
            Self::Held
        } else {
            Self::Tab
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Page {
    Start,
    /// A live list of tabs or files. The overflow control opens the first.
    List(Section),
    /// Headings of the active note.
    Overview,
    /// Folded header commands and the way to every other action.
    More,
    /// Every action the active document supports.
    Actions,
    /// What the document status reports, with a link to File details.
    Document,
}

impl Page {
    /// What the live list on this page shows.
    fn section(self) -> Option<Section> {
        match self {
            Self::List(section) => Some(section),
            _ => None,
        }
    }

    /// Whether the menu's scroll position belongs to its rows.
    fn scrolls_rows(self) -> bool {
        !matches!(self, Self::List(_) | Self::Document | Self::Overview)
    }
}

/// The header control a menu hangs from.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Trigger {
    Overflow,
    Plus,
    More,
}

impl Trigger {
    /// Pages reached from More stay under it, and a list stays under the menu
    /// that led to it. Document details needs the same File menu beneath but
    /// takes its place from the status.
    fn new(page: Page, open: Option<Self>) -> Self {
        match page {
            Page::Start => Self::Plus,
            Page::List(_) => open.unwrap_or(Self::Overflow),
            Page::Overview | Page::More | Page::Actions | Page::Document => Self::More,
        }
    }
}

/// Map portable offers to the desktop routes shared by both menus.
fn actions(screen: &Screen, pending: Pending, open: OpenId) -> Vec<(Home, Tool, Action)> {
    offers(screen, pending, open)
        .into_iter()
        .map(|(home, tool, command)| (home, tool, Action::from(command)))
        .collect()
}

/// Keep native restrictions out of the portable order. An empty command
/// page still participates in refresh so its last row can be withdrawn.
fn command_page(
    page: Page,
    active: Option<(&Screen, OpenId)>,
    pending: Pending,
    header: Option<&header_layout::DocumentHeader>,
    settings_available: bool,
) -> Option<Vec<(Tool, Action)>> {
    let mut rows = match (page, active) {
        (Page::More, Some((screen, open))) => more_actions(
            screen,
            pending,
            header.is_some_and(|header| header.plus.is_some()),
            header.is_some_and(|header| header.file.is_some()),
            open,
        ),
        (Page::Actions, Some((screen, open))) => actions(screen, pending, open)
            .into_iter()
            .map(|(_, tool, action)| (tool, action))
            .collect(),
        (Page::More, None) => pending
            .settings()
            .into_iter()
            .map(|(_, tool, command)| (tool, Action::from(command)))
            .collect(),
        _ => return None,
    };
    if !settings_available {
        rows.retain(|(_, action)| !matches!(action, Action::Settings));
    }
    Some(rows)
}

/// Actions whose control folded away, then those that live in More.
fn more_actions(
    screen: &Screen,
    pending: Pending,
    plus: bool,
    file: bool,
    open: OpenId,
) -> Vec<(Tool, Action)> {
    let mut list: Vec<_> = actions(screen, pending, open)
        .into_iter()
        .filter(|(home, ..)| match home {
            Home::Plus => !plus,
            Home::File => !file,
            Home::More => true,
            Home::Window => false,
        })
        .map(|(_, tool, action)| (tool, action))
        .collect();
    list.push((Tool::AllActions, Action::Page(Page::Actions)));
    list
}

#[derive(Debug, PartialEq, Eq)]
enum Activity {
    Keep,
    Cancel,
    Work,
}

fn check_key(event: &KeyDownEvent, close_focused: bool) -> Activity {
    let key = &event.keystroke;
    if key.is_modifier_key()
        || close_request(event, true).is_some()
        || (close_focused && matches!(key.key.as_str(), "enter" | "space"))
    {
        Activity::Keep
    } else if key.key == "escape" {
        Activity::Cancel
    } else {
        Activity::Work
    }
}

fn check_press(target: Option<modal::Target>, epoch: u64) -> Activity {
    match target {
        Some(modal::Target::Desktop(current, CLOSE_TAB)) if current == epoch => Activity::Keep,
        Some(_) => Activity::Cancel,
        None => Activity::Work,
    }
}

// A control such as Files can occlude its parent. Observe the window directly,
// then let the pressed control claim the event before deciding what to report.
pub(super) fn check_pointer_activity(cx: &Context<Host>) -> impl IntoElement {
    let host = cx.weak_entity();
    gpui::canvas(
        |_, _, _| (),
        move |_, (), window, _| {
            window.on_mouse_event(move |_: &gpui::MouseDownEvent, phase, window, cx| {
                if !phase.capture() {
                    return;
                }
                let _ = host.update(cx, |host, cx| {
                    let Some(check) = host.tabs.checking.as_ref().map(|pending| pending.check)
                    else {
                        return;
                    };
                    cx.defer_in(window, move |host, _, cx| {
                        if !host.owns_check(check) {
                            return;
                        }
                        match check_press(
                            host.modal_press.map(|press| press.target()),
                            host.tabs.epoch,
                        ) {
                            Activity::Keep => {}
                            Activity::Cancel => host.cancel_check(cx),
                            Activity::Work => host.stop_for_input(cx),
                        }
                    });
                });
            });
        },
    )
    .absolute()
    .size_0()
}

/// Forget a press once its release has been handled. A row gets no click when
/// the pointer is released elsewhere, so its press would otherwise stay.
pub(super) fn press_release(cx: &Context<Host>) -> impl IntoElement {
    let host = cx.weak_entity();
    gpui::canvas(
        |_, _, _| (),
        move |_, (), window, _| {
            window.on_mouse_event(move |_: &gpui::MouseUpEvent, phase, window, cx| {
                if phase.capture() {
                    let host = host.clone();
                    // Let a click on the same row use the press first.
                    window.defer(cx, move |_, cx| {
                        let _ = host.update(cx, |host, _| host.modal_press = None);
                    });
                }
            });
        },
    )
    .absolute()
    .size_0()
}

/// What a menu row shows.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Entry {
    Tool(Tool),
    /// A file, by its name and folder, with its type.
    File(String, FileType),
}

impl Entry {
    fn label(&self) -> &str {
        match self {
            Self::Tool(tool) => tool.label(),
            Self::File(label, _) => label,
        }
    }

    fn icon(&self) -> Icon {
        match self {
            Self::Tool(tool) => tool.icon(),
            Self::File(_, kind) => kind.icon(),
        }
    }
}

struct MenuRow<F = FocusHandle> {
    entry: Entry,
    action: Action,
    focus: F,
}

/// Whether a menu's rows still match the commands it should offer.
fn same_commands<F>(rows: &[MenuRow<F>], next: &[(Tool, Action)]) -> bool {
    rows.len() == next.len()
        && rows.iter().zip(next).all(|(row, (tool, action))| {
            row.entry == Entry::Tool(*tool)
                && match (&row.action, action) {
                    (Action::Find(old), Action::Find(new)) => old == new,
                    (Action::Table(old, _), Action::Table(new, _)) => old == new,
                    (Action::Control(_, _, old), Action::Control(_, _, new)) => old == new,
                    _ => true,
                }
        })
}

/// Replace a menu's commands. A command that stays keeps its focus target.
fn carry_rows<F>(
    mut previous: Vec<MenuRow<F>>,
    next: Vec<(Tool, Action)>,
    mut fresh: impl FnMut() -> F,
) -> Vec<MenuRow<F>> {
    next.into_iter()
        .map(|(tool, action)| {
            let entry = Entry::Tool(tool);
            let kept = previous.iter().position(|row| row.entry == entry);
            let focus = kept.map_or_else(&mut fresh, |index| previous.swap_remove(index).focus);
            MenuRow {
                entry,
                action,
                focus,
            }
        })
        .collect()
}

#[derive(Clone)]
enum Action {
    /// A control projected by the document, bound to the state it was shown for.
    Control(ControlId, Intent, Option<pell_views::surface::SurfaceKey>),
    Table(
        pell_views::surface::SurfaceKey,
        pell_views::presentation::table_tools::TableTool,
    ),
    Find(pell_views::surface::SurfaceKey),
    Page(Page),
    Settings,
    Command(FileCommand),
    Switch(OpenId),
    Details,
    Close,
    Open(PathBuf),
    /// A row of the headings in Document overview.
    Heading(usize),
}

impl From<Command> for Action {
    fn from(command: Command) -> Self {
        match command {
            Command::Find(key) => Self::Find(key),
            Command::Table(key, tool) => Self::Table(key, tool),
            Command::File(file) => Self::Command(file),
            Command::Control(id, intent, key) => Self::Control(id, intent, key),
            Command::FileDetails => Self::Details,
            Command::Close => Self::Close,
            Command::Recent => Self::Page(Page::List(Section::Recent)),
            Command::OpenTabs => Self::Page(Page::List(Section::Tabs)),
            Command::UnsavedTabs => Self::Page(Page::List(Section::Unsaved)),
            Command::Overview => Self::Page(Page::Overview),
            Command::DocumentDetails => Self::Page(Page::Document),
            Command::Settings => Self::Settings,
        }
    }
}

impl Action {
    fn allowed(&self, sessions: &WindowSessions) -> bool {
        match self {
            Self::Find(key) => {
                sessions.active_id() == Some(key.open)
                    && sessions
                        .active()
                        .and_then(|s| pell_views::commands::find::target(s, key.open))
                        == Some(*key)
            }
            Self::Control(_, intent, key) => sessions.allows_command_control(*intent, *key),
            _ => true,
        }
    }

    /// Whether the note must show afterwards, even if Files covers it now.
    fn shows_text(&self) -> bool {
        matches!(self, Self::Control(..) | Self::Table(..) | Self::Heading(_))
    }
}

pub(super) struct Menu {
    page: Page,
    trigger: Trigger,
    rows: Vec<MenuRow>,
    scroll: ScrollHandle,
    revealed: Cell<Option<ActionReveal>>,
    overview: Option<overview::Overview>,
}

impl Menu {
    /// The focused row to scroll to after a resize, new rows or a focus change.
    /// Tab lists and the document pages keep their own scroll position.
    fn reveal(
        &self,
        focused: Option<usize>,
        client: Size<Pixels>,
        epoch: u64,
        pressing: bool,
    ) -> Option<usize> {
        let focused = focused
            .filter(|_| self.page.scrolls_rows())
            .map(|item| ActionReveal {
                item,
                viewport: client,
                generation: epoch,
                row_height: px(pell_design::CONTROL_HEIGHT),
            });
        reveal_action(&self.revealed, focused, pressing)
    }
}

impl Host {
    pub(super) fn desktop_current(&self, epoch: u64) -> bool {
        self.tabs.epoch == epoch
            && self.dialog.is_none()
            && !self.file_locked()
            && self.file_lifecycle.review().is_none()
            && !self.sidebar_menu_open()
            && (self.tabs.menu.is_some() || self.panel.is_none())
    }
    pub(super) fn hide_desktop_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = self.tabs.menu.take() {
            if menu.page.section().is_some() {
                self.retire_menu_list(window, cx);
            }
            self.tabs.scans.cancel();
            self.tabs.epoch += 1;
            self.modal_press = None;
        }
    }

    pub(super) fn start_open(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.file_in_flight() {
            self.hold_file_work(cx);
            self.cancel_panel(window, cx);
            return;
        }
        self.sidebar.dismiss_sheet();
        if self.panel.is_none() {
            self.begin_panel(
                FileMenu::leading(self.chrome(window).show_identity),
                window,
                cx,
            );
        }
        if let Some(files) = self.files
            && let Some(job) = self
                .file_lifecycle
                .open_path(self.sessions.file_source(), path)
        {
            if let Some(panel) = &self.panel {
                window.focus(&panel.focus, cx);
            }
            self.spawn_file(job, files, window, cx);
        } else {
            self.cancel_panel(window, cx);
        }
    }

    pub(super) fn command_focus(&self) -> Option<&FocusHandle> {
        self.tabs
            .menu
            .as_ref()
            .filter(|menu| matches!(menu.page, Page::More | Page::Actions))
            .and_then(|menu| menu.rows.first())
            .map(|row| &row.focus)
    }

    /// Retire the menu without briefly restoring document input. The menu
    /// row will be gone when Settings closes, but More is still available.
    pub(super) fn leave_settings_menu(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<FocusHandle> {
        self.hide_desktop_menu(window, cx);
        self.panel = None;
        self.file_lifecycle.dismiss();
        self.buttons.get(&("desktop", MORE)).cloned()
    }

    fn desktop_action(
        &self,
        face: Stateful<Div>,
        slot: usize,
        focus: &FocusHandle,
        action: Action,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let epoch = self.tabs.epoch;
        let tab_close = slot == CLOSE_TAB && matches!(action, Action::Close);
        let face = if tab_close
            || matches!(
                action,
                Action::Settings | Action::Find(_) | Action::Page(Page::More)
            ) {
            let host = cx.weak_entity();
            let accessible = action.clone();
            face.on_a11y_action(gpui::accesskit::Action::Click, move |_, window, cx| {
                let _ = host.update(cx, |host, cx| {
                    if host.desktop_current(epoch) {
                        host.modal_press = None;
                        host.activate_desktop(accessible.clone(), window, cx);
                    }
                });
            })
        } else {
            face
        };
        // A held pointer press must leave the input client focused until
        // release. Keyboard and accessibility focus still belong to the X.
        if tab_close {
            let host = cx.weak_entity();
            let destination = focus.clone();
            let face = face.on_a11y_action(gpui::accesskit::Action::Focus, move |_, window, cx| {
                let _ = host.update(cx, |host, cx| {
                    if host.desktop_current(epoch) && !destination.is_focused(window) {
                        host.modal_press = None;
                        window.focus(&destination, cx);
                    }
                });
            });
            return self.guarded_toggle(
                face,
                modal::Target::Desktop(epoch, slot),
                focus,
                cx,
                |host, _, window, cx| host.activate_desktop(Action::Close, window, cx),
            );
        }
        self.guarded_action(
            face,
            modal::Target::Desktop(epoch, slot),
            focus,
            cx,
            move |host, w, cx| host.activate_desktop(action.clone(), w, cx),
        )
    }

    pub(super) fn empty_more(
        &mut self,
        root: Stateful<Div>,
        p: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        self.tabs.header = None;
        if self.files.is_none() || self.opening.is_some() || self.dialog.is_some() {
            return root;
        }
        let chrome = self.chrome(window);
        self.islands.view = true;
        let active = self.tabs.menu.is_none() && self.settings_allowed();
        let kind = if active {
            ButtonKind::Quiet
        } else {
            ButtonKind::Disabled
        };
        let id = ("desktop", MORE);
        let face = button(self.tab_navigation, cx, p, id, Tool::More.label(), kind)
            .min_w(chrome.button)
            .w(chrome.button)
            .px_0()
            .child(icon(Tool::More.icon(), IconSize::Medium, p.ink));
        let face = if active {
            let focus = self.button_focus(id, cx).clone();
            self.desktop_action(face, MORE, &focus, Action::Page(Page::More), cx)
        } else {
            face
        };
        let root = root.child(
            super::island(p)
                .absolute()
                .top(px(frame::TOP))
                .right(chrome.trailing)
                .child(face),
        );
        if self.tabs.menu.is_some() {
            self.follow_commands(window, cx);
            self.desktop_menu(root, p, window, cx)
        } else {
            root
        }
    }

    fn activate_desktop(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(action, Action::Find(_)) {
            if self.tabs.menu.is_some()
                && action.allowed(&self.sessions)
                && !self.find_unavailable()
            {
                self.hide_desktop_menu(window, cx);
                self.panel = None;
                self.file_lifecycle.dismiss();
                self.open_find(window, cx);
                cx.notify();
            }
            return;
        }
        if matches!(action, Action::Close) {
            if self.checking_close(cx) {
                return;
            }
        } else {
            self.cancel_check(cx);
        }
        if !action.allowed(&self.sessions) {
            return;
        }
        if matches!(action, Action::Settings) {
            if self.command_focus().is_some() {
                self.open_settings(window, cx);
            }
            return;
        }
        let blocked = match action {
            Action::Command(_) => false,
            Action::Close => self.commit_before_close(window, cx),
            _ => self.commit_table_input(window, cx),
        };
        if blocked {
            return;
        }
        if let Action::Page(page) = action {
            self.show_desktop_menu(page, window, cx);
            return;
        }
        if let Action::Heading(row) = action
            && !self.reach_heading(row, window, cx)
        {
            return;
        }
        self.hide_desktop_menu(window, cx);
        match action {
            Action::Command(cmd) => {
                self.run_file(self.file_target(), cmd, window, cx);
                return;
            }
            Action::Open(path) => {
                self.start_open(path, window, cx);
                return;
            }
            Action::Details => {
                // The panel beneath this menu holds the complete fallback File menu.
                self.show_destination(window, cx);
                return;
            }
            Action::Page(_) => unreachable!(),
            _ => {}
        }
        self.panel = None;
        self.file_lifecycle.dismiss();
        if action.shows_text() {
            self.sidebar.dismiss_sheet();
        }
        match action {
            Action::Table(key, tool) => self.activate_table_tool(key, tool, window, cx),
            Action::Switch(id) => self.switch_tab(id, window, cx),
            Action::Control(id, intent, _) => {
                self.activate(id, intent, window, cx);
                if intent.is_document() {
                    // Return to the text, not to the control's own button.
                    self.focus_screen(window, cx);
                }
            }
            Action::Close => self.close_tab(window, cx),
            Action::Heading(_) => {
                self.sessions.yield_focus();
                self.editor.reveal();
                self.focus_editor(window, cx);
            }
            _ => {}
        }
        cx.notify();
    }
}

impl Host {
    pub(super) fn pending_commands(&self) -> Pending {
        if self.file_in_flight() {
            Pending::Save
        } else if self.sessions.opening() {
            Pending::Opens
        } else {
            Pending::Nothing
        }
    }

    fn command_rows(&self, page: Page) -> Option<Vec<(Tool, Action)>> {
        let mut rows = command_page(
            page,
            self.sessions.active().zip(self.sessions.active_id()),
            self.pending_commands(),
            self.tabs.header.as_ref(),
            self.settings_available(),
        )?;
        rows.retain(|(_, action)| {
            action.allowed(&self.sessions)
                && (!matches!(action, Action::Find(_)) || !self.find_unavailable())
        });
        Some(rows)
    }

    /// Resizing and finished file work change what an open menu may offer.
    /// Update it after this render, before the next input arrives.
    pub(super) fn follow_commands(&mut self, window: &Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.tabs.rechecked) && self.tabs.list.is_some() {
            let host = cx.weak_entity();
            window.defer(cx, move |window, cx| {
                let _ = host.update(cx, |host, cx| host.refresh_tab_list(window, cx));
            });
        }
        let stale = self.tabs.menu.as_ref().is_some_and(|menu| {
            self.command_rows(menu.page)
                .is_some_and(|next| !same_commands(&menu.rows, &next))
        });
        if stale {
            let host = cx.weak_entity();
            window.defer(cx, move |window, cx| {
                let _ = host.update(cx, |host, cx| host.refresh_commands(window, cx));
            });
        }
    }

    fn refresh_commands(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = self.tabs.menu.as_ref().map(|menu| menu.page) else {
            return;
        };
        let Some(next) = self.command_rows(page) else {
            return;
        };
        if next.is_empty() {
            self.cancel_panel(window, cx);
            return;
        }
        let Some(menu) = self
            .tabs
            .menu
            .as_mut()
            .filter(|menu| !same_commands(&menu.rows, &next))
        else {
            return;
        };
        let focused = menu
            .rows
            .iter()
            .find(|row| row.focus.is_focused(window))
            .map(|row| row.focus.clone());
        let previous = std::mem::take(&mut menu.rows);
        menu.rows = carry_rows(previous, next, || cx.focus_handle().tab_stop(true));
        if let Some(focused) = focused {
            // Both menus end in a page link. Land there when the focused
            // command is gone, so a repeated Enter cannot run another one.
            let last = menu.rows.len() - 1;
            let kept = menu.rows.iter().position(|row| row.focus == focused);
            let index = kept.unwrap_or(last);
            window.focus(&menu.rows[index].focus, cx);
            menu.scroll.scroll_to_item(index);
        }
        // A press on the old rows must not run anything in the new ones.
        self.tabs.epoch += 1;
        self.modal_press = None;
        cx.notify();
    }

    pub(super) fn show_desktop_menu(
        &mut self,
        page: Page,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.file_locked()
            || self.dialog.is_some()
            || self.style_open()
            || (self.window_empty() && (page != Page::More || !self.settings_allowed()))
        {
            return;
        }
        self.end_input(window, cx);
        self.press = None;
        self.modal_press = None;
        self.tabs.epoch += 1;
        let trigger = Trigger::new(page, self.tabs.menu.as_ref().map(|menu| menu.trigger));
        if self.panel.is_none() {
            let menu = if trigger == Trigger::More {
                // File details and its Back button need the File menu beneath.
                FileMenu::File
            } else {
                FileMenu::leading(self.chrome(window).show_identity)
            };
            self.begin_navigation(menu, window, cx);
        }
        let mut rows = Vec::new();
        let mut row = |entry, action| {
            rows.push(MenuRow {
                entry,
                action,
                focus: cx.focus_handle().tab_stop(true),
            })
        };
        if let Some(commands) = self.command_rows(page) {
            for (tool, action) in commands {
                row(Entry::Tool(tool), action);
            }
        } else if page == Page::Start {
            let mut run = |cmd: FileCommand| {
                row(Entry::Tool(cmd.tool()), Action::Command(cmd));
            };
            run(FileCommand::New);
            run(FileCommand::Open);
            if !self.chrome(window).show_identity
                && let Some(Screen::Example(p)) = self.sessions.active()
            {
                if p.can_save() {
                    run(FileCommand::Save);
                }
                run(FileCommand::SaveAs);
            }
            if !self.chrome(window).show_identity
                && self.sessions.active().and_then(Screen::details).is_some()
            {
                row(Entry::Tool(Tool::FileDetails), Action::Details);
            }
            row(
                Entry::Tool(Tool::UnsavedTabs),
                Action::Page(Page::List(Section::Unsaved)),
            );
            for path in self.tabs.recent.iter().take(RECENT_ROWS) {
                let name = CloseRequest::native_label(path.file_name().unwrap_or_default());
                let kind = FileType::of(&name);
                let parent = path
                    .parent()
                    .and_then(Path::file_name)
                    .map(CloseRequest::native_label)
                    .unwrap_or_default();
                row(
                    Entry::File(format!("{name} · {parent}"), kind),
                    Action::Open(path.clone()),
                );
            }
            if self.tabs.recent.len() > RECENT_ROWS {
                row(
                    Entry::Tool(Tool::Recent),
                    Action::Page(Page::List(Section::Recent)),
                );
            }
        } else if page == Page::Overview {
            // A way back, and a focus target when there are no headings.
            row(
                Entry::Tool(Tool::BackToActions),
                Action::Page(Page::Actions),
            );
        } else if page == Page::Document {
            row(Entry::Tool(Tool::FileDetails), Action::Details);
        }
        self.tab_navigation = window.last_input_was_keyboard();
        let previous = self.tabs.menu.take();
        if previous.is_some_and(|menu| menu.page.section().is_some()) {
            self.retire_menu_list(window, cx);
        }
        self.tabs.scans.cancel();
        let overview = (page == Page::Overview).then(|| overview::Overview::new(cx));
        let focus = if let Some(section) = page.section() {
            self.mount_tab_list(section, window, cx)
        } else if let Some(overview) = &overview {
            overview.status().clone()
        } else if let Some(first) = rows.first() {
            first.focus.clone()
        } else {
            self.cancel_panel(window, cx);
            return;
        };
        window.focus(&focus, cx);
        self.tabs.menu = Some(Menu {
            page,
            trigger,
            rows,
            scroll: ScrollHandle::new(),
            revealed: Cell::new(None),
            overview,
        });
        if page == Page::Overview {
            self.scan_headings(window, cx);
        }
        cx.notify();
    }

    pub(super) fn check_key_activity(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(check) = self.tabs.checking.as_ref().map(|pending| pending.check) else {
            return false;
        };
        let close_focused = self
            .buttons
            .get(&("desktop", CLOSE_TAB))
            .is_some_and(|focus| focus.is_focused(window));
        match check_key(event, close_focused) {
            Activity::Keep => {}
            Activity::Cancel => {
                if self.cancel_visible_check(cx) {
                    window.prevent_default();
                    cx.stop_propagation();
                    return true;
                }
                self.cancel_check(cx);
            }
            Activity::Work => {
                // A shortcut may switch tabs or open a panel during dispatch.
                cx.defer_in(window, move |host, _, cx| {
                    if host.owns_check(check) {
                        if host.menu_open() || host.tabs.menu.is_some() {
                            host.cancel_check(cx);
                        } else {
                            host.stop_for_input(cx);
                        }
                    }
                });
            }
        }
        false
    }

    pub(super) fn desktop_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.dialog.is_some() || self.panel.is_some() || self.file_locked() {
            return false;
        }
        let k = &event.keystroke;
        let m = k.modifiers;
        if let Some(close) = close_request(event, true) {
            if close {
                self.close_tab(window, cx);
            }
        } else if m.control && !m.alt && k.key == "tab" {
            let n = self.sessions.count();
            let delta = if m.shift { n.saturating_sub(1) } else { 1 };
            // With no tabs there is no next one, and the key does nothing.
            let next = (self.sessions.active_index() + delta).checked_rem(n);
            if let Some((id, _)) = next.and_then(|next| self.sessions.at(next)) {
                self.switch_tab(id, window, cx);
            }
        } else {
            return false;
        }
        window.prevent_default();
        cx.stop_propagation();
        true
    }

    fn desktop_menu_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Rows see this key later and can start their own press.
        retire_press(&mut self.modal_press, event);
        if self.key_hint_key(event, window, cx) {
            return;
        }
        if self.tab_filter_composing(event, window, cx) {
            // The window must not move focus either. Other keys still reach the
            // platform, which may turn them into text.
            if matches!(event.keystroke.key.as_str(), "tab" | "escape") {
                cx.stop_propagation();
            }
            return;
        }
        let Some(menu) = &self.tabs.menu else { return };
        // These menus omit Close tab while file work is pending. Its shortcut
        // still reaches the refusal that explains why.
        let offered = matches!(menu.page, Page::More | Page::Actions);
        if let Some(close) = close_request(event, offered) {
            if close && self.window_empty() {
                self.cancel_panel(window, cx);
            } else if close {
                self.close_from_menu(window, cx);
            }
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        if self.document_details_key(event, cx) {
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        let key = &event.keystroke;
        if menu.page.section().is_some() && key.key != "escape" {
            self.tab_list_key(event, window, cx);
            return;
        }
        if menu.page == Page::Overview && key.key != "escape" {
            self.overview_key(event, window, cx);
            return;
        }
        let n = menu.rows.len();
        let current = menu
            .rows
            .iter()
            .position(|row| row.focus.is_focused(window))
            .unwrap_or_default();
        let at = match key.key.as_str() {
            "escape" => {
                if !event.is_held {
                    self.cancel_panel(window, cx);
                }
                None
            }
            _ if n == 0 => return,
            "home" => Some(0),
            "end" => Some(n - 1),
            "up" => Some((current + n - 1) % n),
            "down" => Some((current + 1) % n),
            "tab" => Some((current + if key.modifiers.shift { n - 1 } else { 1 }) % n),
            _ => return,
        };
        if let Some(i) = at
            && let Some(menu) = &self.tabs.menu
        {
            self.tab_navigation = true;
            window.focus(&menu.rows[i].focus, cx);
            if menu.page.scrolls_rows() {
                menu.scroll.scroll_to_item(i);
            }
            cx.notify();
        }
        window.prevent_default();
        cx.stop_propagation();
    }

    pub(super) fn desktop_menu(
        &self,
        root: Stateful<Div>,
        p: Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let menu = self.tabs.menu.as_ref().expect("mounted navigation");
        let epoch = self.tabs.epoch;
        let start = menu.page == Page::Start;
        let chrome = self.chrome(window);
        let client = window.viewport_size();
        let top = px(frame::TOP + frame::GROUP + 6.).max(chrome.depth);
        let commands = start || matches!(menu.page, Page::More | Page::Actions);
        let width = px(if commands { 252. } else { 304. }).min(client.width - px(20.));
        let trigger = match menu.trigger {
            Trigger::Overflow => self.overflow_left(chrome),
            Trigger::Plus => self.plus_left(chrome),
            Trigger::More if self.window_empty() => chrome.empty_more_left(client.width),
            Trigger::More => self.more_left(chrome),
        };
        let left = px(header_layout::menu_left(
            trigger.into(),
            width.into(),
            client.width.into(),
        ));
        let focused = menu
            .rows
            .iter()
            .position(|row| row.focus.is_focused(window));
        let pressing = self.modal_press.is_some();
        if let Some(item) = menu.reveal(focused, client, epoch, pressing) {
            menu.scroll.scroll_to_item(item);
        }
        let document = menu.page == Page::Document;
        let overview = menu.page == Page::Overview;
        let list = menu.page.section();
        let role = if list.is_some() || document || overview {
            Role::Dialog
        } else {
            Role::Menu
        };
        let label = match menu.page {
            Page::Start => text::START,
            Page::List(section) => section.label(),
            Page::More => text::MORE,
            Page::Actions => text::ALL_ACTIONS,
            Page::Overview => text::DOCUMENT_OVERVIEW,
            Page::Document => text::DOCUMENT_DETAILS,
        };
        let card = modal::menu_card(("desktop-menu", epoch), p)
            .absolute()
            .role(role)
            .aria_label(label)
            .a11y_synthetic_children(|b| b.parent_node().set_modal());
        let rows: Vec<_> = menu
            .rows
            .iter()
            .enumerate()
            .map(
                |(
                    i,
                    MenuRow {
                        entry,
                        action,
                        focus,
                    },
                )| {
                    // A link in the overview keeps its slot as headings arrive.
                    let slot = if overview {
                        overview::link_slot(i, menu.rows.len())
                    } else {
                        i
                    };
                    let label: gpui::SharedString = entry.label().to_owned().into();
                    let shortcut = match action {
                        Action::Find(_) => Some(pell_views::commands::find::SHORTCUT),
                        Action::Settings => {
                            Some(pell_views::preferences::labels::SETTINGS_SHORTCUT)
                        }
                        Action::Command(cmd) => {
                            Some((cmd.shortcut_labels()[0], cmd.accessible_shortcuts()))
                        }
                        _ => None,
                    };
                    let row = button(
                        self.tab_navigation,
                        cx,
                        p,
                        ("nav-row", slot),
                        text::FILES,
                        ButtonKind::Quiet,
                    )
                    .role(if document || overview {
                        Role::Button
                    } else {
                        Role::MenuItem
                    })
                    .aria_label(label.clone())
                    .justify_start()
                    .flex_none()
                    .w_full()
                    .when_some(shortcut, |el, (_, keys)| el.aria_keyshortcuts(keys))
                    .child(lead(entry.icon(), p.ink))
                    .child(
                        div()
                            .truncate()
                            .flex_1()
                            .min_w_0()
                            .child(gpui::Text::new_inaccessible(label)),
                    )
                    .when_some(shortcut, |el, (label, _)| {
                        el.child(
                            div()
                                .flex_none()
                                .text_size(px(12.))
                                .text_color(gpui::rgb(p.quiet))
                                .child(gpui::Text::new_inaccessible(label.into())),
                        )
                    });
                    self.desktop_action(row, slot, focus, action.clone(), cx)
                },
            )
            .collect();
        let inset = surfaces::recipe(p, SurfaceRole::Menu).geometry.inset;
        let room = client.height - top - px(14. + 2. * inset);
        let list = list.and_then(|_| self.menu_list(room.into(), p, cx));
        let headings = self.overview_body(menu, room.into(), p, cx);
        let card = if document {
            self.document_details(card, menu, rows, p, window)
        } else {
            card.left(left)
                .top(top)
                .w(width)
                .max_h(client.height - top - px(14.))
                .track_scroll(&menu.scroll)
                .children(headings.into_iter().flatten())
                .children(rows)
                .children(list.into_iter().flatten())
        };
        root.capture_key_down(cx.listener(Host::desktop_menu_key))
            .capture_key_up(cx.listener(|host, event, window, cx| {
                host.tab_list_key_up(event, window, cx);
            }))
            .child(div().absolute().inset_0().occlude().on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|h, _, w, cx| {
                    h.cancel_panel(w, cx);
                    cx.stop_propagation();
                }),
            ))
            .child(card.occlude())
            .child(press_release(cx))
    }

    /// The header button a file menu opens from, or a leading fallback before
    /// the header is measured.
    pub(super) fn menu_face(&self, trailing: bool, chrome: super::chrome::Chrome) -> Bounds {
        self.tabs.header.as_ref().map_or_else(
            || {
                let start = f32::from(chrome.new_left()) + pell_design::ISLAND_INSET;
                Bounds {
                    start,
                    end: start + f32::from(chrome.button),
                }
            },
            |header| header.menu_face(trailing),
        )
    }

    /// The edge of plus, or of More once plus has folded.
    fn plus_left(&self, chrome: super::chrome::Chrome) -> Pixels {
        px(self.menu_face(false, chrome).start - pell_design::ISLAND_INSET)
    }

    fn more_left(&self, chrome: super::chrome::Chrome) -> Pixels {
        self.tabs
            .header
            .as_ref()
            .map_or(chrome.new_left(), |header| {
                px(header.more.start - pell_design::ISLAND_INSET)
            })
    }

    /// The header control that takes over this focus, if its own control left
    /// the header. Nothing does while the header is waiting behind a menu or
    /// decision, as its controls cannot hold focus then.
    pub(super) fn header_fallback(
        &self,
        focus: &FocusHandle,
        window: &Window,
    ) -> Option<FocusHandle> {
        let is = |id: ControlId| self.buttons.get(&id) == Some(focus);
        let held = if is(super::files::FILE_BUTTON) {
            Held::File
        } else if is(("desktop", VIEW)) {
            Held::View
        } else if PLUS_BUTTONS.into_iter().any(is) {
            Held::Plus
        } else {
            let (id, _) = self.tabs.focus.iter().find(|(_, tab)| *tab == focus)?;
            Held::Tab(self.sessions.position(*id)?)
        };
        let slot = stand_in(self.tabs.header.as_ref()?, held)?;
        self.buttons
            .get(&("desktop", slot))
            .filter(|focus| focus.is_rendered(window))
            .cloned()
    }

    /// The overflow control's edge. A wider window can remove the control while
    /// its list is open, which leaves plus as the nearest anchor.
    fn overflow_left(&self, chrome: super::chrome::Chrome) -> Pixels {
        self.tabs
            .header
            .as_ref()
            .and_then(header_layout::DocumentHeader::overflow_start)
            .map_or_else(|| self.plus_left(chrome), px)
    }

    /// Place Files, the tabs with plus centered on the document pane, then File
    /// and More. A folded button is left out, and More lists its commands.
    /// Behind a leave decision this paints the same faces without interaction.
    pub(super) fn desktop_header(
        &mut self,
        root: Stateful<Div>,
        p: Palette,
        controls: HeaderControls,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        self.checking_close(cx);
        // The comparison callback has no Window. Restore focus once the
        // new controls have been painted, before the next input.
        if std::mem::take(&mut self.tabs.recheck_focus) {
            let host = cx.weak_entity();
            let active = self.sessions.active_id();
            let scope = self.file_scope();
            window.defer(cx, move |window, cx| {
                let _ = host.update(cx, |host, cx| {
                    if active != host.sessions.active_id() || scope != host.file_scope() {
                        return;
                    }
                    if let Some(focus) = host.file_review_focus() {
                        window.focus(focus, cx);
                    } else if let Some(dialog) = &host.dialog {
                        window.focus(&dialog.cancel, cx);
                    } else if let Some(panel) = &host.panel {
                        window.focus(&panel.focus, cx);
                    } else if !host.menu_open() {
                        host.focus_screen(window, cx);
                    }
                });
            });
        }
        let chrome = self.chrome(window);
        let client = window.viewport_size().width;
        let icons = client > px(COMPACT_WIDTH);
        let epoch = self.tabs.epoch;
        self.sync_tab_focus(cx);
        let tabs = self.shell_tabs();
        let widths: Vec<f32> = tabs
            .iter()
            .map(|face| {
                let (name, folder) = face.parts();
                let title = title_width(window, name) + title_width(window, folder);
                tab_width(title, icons, face.tab.active)
            })
            .collect();
        let destination = self.sessions.active().and_then(header_destination);
        let mut input = chrome.header_input(
            client,
            self.document_pane(window),
            self.islands.identity,
            &widths,
            self.sessions.active_index(),
            overflow_width(window, tabs.len()),
        );
        input.view = destination.is_some();
        let table_live = self.table_surface().is_some();
        let brush = (table_live || destination.is_some())
            && self
                .sessions
                .active()
                .and_then(pell_views::presentation::styles::Target::mounted)
                .is_some();
        let header = header_layout::document_header_with_styles(input, brush);
        self.islands.workspace = Some(super::chrome::WorkspaceIslands::document(
            &header,
            self.caption,
            client,
        ));
        let state = HeaderState::new(
            self.dialog.is_some(),
            self.file_locked() || self.menu_open(),
        );
        let state = if self.style_open() {
            HeaderState::Passive
        } else {
            state
        };
        let passive = state == HeaderState::Passive;
        let movable = state == HeaderState::Live && tabs.len() > 1;
        #[cfg(target_os = "macos")]
        self.tabs
            .settle_move(movable && window.is_window_active(), window, cx);
        // Nothing listens for the release behind a menu or decision.
        if !movable && self.tabs.gesture.cancel() {
            Self::stop_native_drag(window, cx);
        }
        let (plus, file) = if passive {
            let face = |id, label| passive_face(button(false, cx, p, id, label, ButtonKind::Quiet));
            let start = face("passive-new", Tool::Start.label());
            let plus = super::icon::face(Tool::Start.icon(), start, p, true)
                .min_w(chrome.button)
                .w(chrome.button)
                .into_any_element();
            let file = header
                .file
                .and_then(|_| self.sessions.active()?.details())
                .map(|details| {
                    super::files::file_face(
                        face("passive-file", text::TITLE),
                        p,
                        details.identity,
                        self.disk_warning().is_some(),
                        p.ink,
                        chrome,
                    )
                    .into_any_element()
                });
            (Some(plus), file)
        } else {
            (controls.plus, controls.file)
        };
        let available = !self.file_locked() && self.panel.is_none();
        let files = self
            .files_toggle(p, available, passive, cx)
            .min_w(chrome.button)
            .w(chrome.button)
            .px_0()
            .child(icon(Tool::Files.icon(), IconSize::Medium, p.ink));
        let host = cx.weak_entity();
        let layer = self.local.layer.clone();
        let mut control = |id: usize, label: String, action: Action| {
            let kind = if state == HeaderState::Disabled {
                ButtonKind::Disabled
            } else {
                ButtonKind::Quiet
            };
            let el = button(
                self.tab_navigation,
                cx,
                p,
                gpui::SharedString::from(format!("desktop-{epoch}-{id}")),
                text::FILES,
                kind,
            )
            .aria_label(label)
            .flex_none()
            .px(px(TAB_PADDING));
            match state {
                HeaderState::Live => {}
                HeaderState::Disabled => return el,
                HeaderState::Passive => return passive_face(el),
            }
            let focus = match &action {
                Action::Switch(tab) => self.tabs.focus[tab].clone(),
                _ => self.button_focus(("desktop", id), cx).clone(),
            };
            self.desktop_action(el, id, &focus, action, cx)
        };
        let destination = destination.and_then(|item| {
            let tool = item.tool?;
            Some(
                control(
                    VIEW,
                    item.label.into(),
                    Action::Control(item.id, item.activation?, None),
                )
                .min_w(chrome.button)
                .w(chrome.button)
                .px_0()
                .child(icon(tool.icon(), IconSize::Medium, p.ink)),
            )
        });
        let more = control(MORE, Tool::More.label().into(), Action::Page(Page::More))
            .min_w(chrome.button)
            .w(chrome.button)
            .px_0()
            .child(icon(Tool::More.icon(), IconSize::Medium, p.ink));
        let mut strip = layer
            .island(p)
            .flex_nowrap()
            .gap(px(header_layout::GAP))
            .absolute()
            .top(px(frame::TOP))
            .left(px(header.strip.start))
            .w(px(header.strip.width()));
        match &header.tabs {
            Fit::Hidden | Fit::OverflowOnly => {}
            Fit::Visible {
                tabs: shown,
                active_width,
                ..
            } => {
                let mut row = div()
                    .id("document-tabs")
                    .when(!passive, |el| {
                        el.role(Role::TabList)
                            .aria_label(text::OPEN_TABS)
                            .aria_size_of_set(tabs.len())
                    })
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(header_layout::GAP));
                for index in shown.clone() {
                    let TabFace { tab, title, .. } = &tabs[index];
                    let (name, folder) = tabs[index].parts();
                    let width = if tab.active {
                        *active_width
                    } else {
                        widths[index]
                    };
                    let room = title_room(width, icons, tab.active);
                    let (fitted, clipped) =
                        fit_title(name, folder, tabs[index].shared, room, |text| {
                            title_width(window, text)
                        });
                    let label = tab.status.label(title);
                    let ink = if tab.active {
                        tab_ink(p, true)
                    } else {
                        layer.detail(p)
                    };
                    let (host, id) = (host.clone(), tab.id);
                    let select = control(FIRST_TAB + index, label, Action::Switch(tab.id))
                        .when(!passive, |el| {
                            el.role(Role::Tab)
                                .aria_selected(tab.active)
                                .aria_position_in_set(index)
                        })
                        .when(movable, |el| reorder::movable(el, id, title, epoch, p, cx))
                        .min_w_0()
                        .w(px(width - if tab.active { TAB_CLOSE } else { 0. }))
                        .justify_start()
                        .gap_0()
                        .text_size(px(TAB_TITLE_SIZE))
                        .font_weight(TAB_TITLE_WEIGHT)
                        .text_color(gpui::rgb(ink))
                        .when(
                            state == HeaderState::Live
                                && (clipped || tab.status != shell::TabStatus::Clean),
                            |el| {
                                // The hover view from the previous fit must retire on reflow.
                                el.child(
                                    div()
                                        .id(("tab-hint", usize::from(clipped)))
                                        .absolute()
                                        .inset_0()
                                        .tooltip(move |_, cx| {
                                            let host = host.clone();
                                            cx.new(|_| TabHint { host, id, clipped }).into()
                                        }),
                                )
                            },
                        )
                        .when(icons, |el| {
                            el.child(
                                div()
                                    .flex_none()
                                    .mr(px(TAB_ICON - ICON_SIZES[0]))
                                    .child(lead(tab.file_type().icon(), ink)),
                            )
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .child(gpui::Text::new_inaccessible(fitted.into())),
                        )
                        .child(
                            div()
                                .flex_none()
                                .w(px(TAB_MARK))
                                .flex()
                                .justify_center()
                                .when(tab.modified, |el| {
                                    el.child(icon(Icon::Dot, IconSize::Medium, ink))
                                }),
                        );
                    let mut face = div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .w(px(width))
                        .child(select);
                    if tab.active {
                        face = surfaces::paint(face, layer.selected(p)).child(
                            control(CLOSE_TAB, Tool::CloseTab.label().into(), Action::Close)
                                .when(movable, |el| reorder::drop_target(el, id, p, cx))
                                .size(px(TAB_CLOSE_FACE))
                                .min_w(px(TAB_CLOSE_FACE))
                                .min_h(px(TAB_CLOSE_FACE))
                                .px_0()
                                .child(text_icon(Tool::CloseTab.icon(), IconSize::Medium)),
                        );
                    }
                    row = row.child(face);
                }
                strip = strip.child(row);
            }
        }
        if let Some(overflow) = header.overflow {
            let count = overflow.counted.then(|| count_label(overflow.hidden));
            let label = text::more_tabs(overflow.hidden);
            strip = strip.child(
                control(OVERFLOW, label, Action::Page(Page::List(Section::Tabs)))
                    .min_w(px(overflow.width))
                    .w(px(overflow.width))
                    .px_0()
                    .whitespace_nowrap()
                    .text_size(px(TAB_TITLE_SIZE))
                    .font_weight(TAB_TITLE_WEIGHT)
                    .gap(px(OVERFLOW_GAP))
                    .children(count.map(|count| gpui::Text::new_inaccessible(count.into())))
                    .child(text_icon(Icon::ChevronDown, IconSize::Medium)),
            );
        }
        let files_left = px(header.files.start);
        // A press between the buttons must not reach what is behind them, which
        // could close a sheet.
        let covered = self.sheet_open();
        let trailing = layer
            .island(p)
            .when(covered, |el| el.occlude())
            .flex_nowrap()
            .gap(px(header_layout::GAP))
            .absolute()
            .top(px(frame::TOP))
            .left(px(header.trailing.start))
            .w(px(header.trailing.width()))
            .children(trailing_controls(
                &header,
                file,
                destination.map(IntoElement::into_any_element),
                header.brush.map(|_| {
                    self.style_entry(
                        p,
                        chrome.button,
                        table_live && state == HeaderState::Live,
                        cx,
                    )
                }),
                more.into_any_element(),
            ));
        let strip = strip
            .when(covered, |el| el.occlude())
            .children(plus.filter(|_| header.plus.is_some()));
        self.tabs.header = Some(header);
        let root = if movable {
            reorder::drag_surface(root, cx)
        } else {
            root
        };
        let root = root
            .child(
                layer
                    .island(p)
                    .when(covered, |el| el.occlude())
                    .absolute()
                    .top(px(frame::TOP))
                    .left(files_left)
                    .child(files),
            )
            .child(strip)
            .child(trailing)
            .children(self.check_notice(p, cx))
            .children(self.tabs.move_status(passive));
        if self.style_open() {
            return root;
        }
        self.style_layer(root, p, !passive && !covered, window, cx)
    }
}

fn header_destination(screen: &Screen) -> Option<pell_views::presentation::Control> {
    let Screen::Example(presenter) = screen else {
        return None;
    };
    presenter.header_destination()
}

/// GPUI traverses the mounted faces in child order. Omit folded faces
/// from the focus chain as well as the visible group.
fn trailing_controls<T>(
    header: &header_layout::DocumentHeader,
    file: Option<T>,
    view: Option<T>,
    brush: Option<T>,
    more: T,
) -> impl Iterator<Item = T> + use<T> {
    [
        file.filter(|_| header.file.is_some()),
        view.filter(|_| header.view.is_some()),
        brush,
        Some(more),
    ]
    .into_iter()
    .flatten()
}

/// A header control that can leave while it has focus.
#[derive(Clone, Copy)]
enum Held {
    /// By its place in the tab order.
    Tab(usize),
    File,
    Plus,
    View,
}

/// The control that still offers what this one did, once the header has no room
/// for it. The overflow control lists every tab, and More the folded commands.
fn stand_in(header: &header_layout::DocumentHeader, held: Held) -> Option<usize> {
    let (gone, slot) = match held {
        Held::Tab(at) => {
            let shown = matches!(&header.tabs, Fit::Visible { tabs, .. } if tabs.contains(&at));
            (!shown && header.overflow.is_some(), OVERFLOW)
        }
        Held::File => (header.file.is_none(), MORE),
        Held::View => (header.view.is_none(), MORE),
        Held::Plus => (header.plus.is_none(), MORE),
    };
    gone.then_some(slot)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HeaderState {
    Live,
    Disabled,
    /// Painted behind a leave decision, which owns all input.
    Passive,
}

impl HeaderState {
    /// A save started by the decision must not change the faces behind it.
    fn new(deciding: bool, unavailable: bool) -> Self {
        if deciding {
            Self::Passive
        } else if unavailable {
            Self::Disabled
        } else {
            Self::Live
        }
    }
}

/// Keep only the style of a button that has no children yet. Focus, listeners,
/// its accessible role and its hit area all stay behind.
pub(super) fn passive_face(mut button: Stateful<Div>) -> Stateful<Div> {
    let id = button
        .interactivity()
        .element_id
        .take()
        .expect("buttons have an ID");
    let mut face = div().id(id);
    *face.style() = std::mem::take(button.style());
    // A cursor style alone would create a hit area.
    face.style().mouse_cursor = None;
    face
}

/// Recent files the plus menu lists before it links to the rest.
const RECENT_ROWS: usize = 3;
/// Header controls after Files. Tabs follow them.
const CLOSE_TAB: usize = 1;
const OVERFLOW: usize = 2;
const MORE: usize = 3;
const VIEW: usize = 4;
const FIRST_TAB: usize = 5;
/// The IDs plus has in an editable note and in a read-only file.
const PLUS_BUTTONS: [ControlId; 2] = [("new-note", 0), ("new-inspection", 0)];
const TAB_PADDING: f32 = 4.;
// Each side also reserves the button's focus border.
const TAB_SIDE: f32 = TAB_PADDING + 2.;
const TAB_TITLE_SIZE: f32 = 12.;
const TAB_TITLE_WEIGHT: FontWeight = FontWeight(550.);
const TAB_ICON: f32 = ICON_SIZES[0] + 4.;
/// Reserved while clean too, so the first edit leaves the header still.
const TAB_MARK: f32 = 14.;
const OVERFLOW_GAP: f32 = 3.;
const TAB_CLOSE_FACE: f32 = 24.;
const TAB_CLOSE: f32 = TAB_CLOSE_FACE + 3.;
const MIN_TAB: f32 = 52.;
const MAX_TAB: f32 = 185.;

/// Between a file name and the folder that tells it apart.
const FOLDER_MARK: &str = " · ";
/// The most of a crowded title its folder can take from the name.
const FOLDER_SHARE: f32 = 0.6;
/// Graphemes a cut folder shows from where it differs, if they fit its share.
const FOLDER_CUE: usize = 3;
/// The most of a shortened name its extension can take from the rest.
const EXTENSION_SHARE: f32 = 0.6;

/// A tab with its title prepared once per document change.
struct TabFace {
    tab: Tab,
    title: String,
    /// Where the file name ends and the folder that tells it apart begins.
    name_end: usize,
    /// How much of the folder's start another tab with this name repeats.
    shared: usize,
}

impl TabFace {
    fn new(tab: Tab, screen: &Screen) -> Self {
        let title = tab_title(&tab);
        let name_end = screen
            .details()
            .map(|details| details.identity.name)
            .filter(|name| title.starts_with(name.as_str()))
            .map_or(title.len(), |name| name.len());
        Self {
            tab,
            title,
            name_end,
            shared: 0,
        }
    }

    fn all<'a>(tabs: impl Iterator<Item = (Tab, &'a Screen)>) -> Vec<Self> {
        let mut faces: Vec<_> = tabs.map(|(tab, screen)| Self::new(tab, screen)).collect();
        for index in 0..faces.len() {
            let (name, folder) = faces[index].parts();
            if folder.is_empty() {
                continue;
            }
            let shared = faces
                .iter()
                .map(Self::parts)
                .filter(|&(other, place)| other == name && place != folder)
                .map(|(_, place)| common_start(folder, place))
                .max();
            faces[index].shared = shared.unwrap_or(0);
        }
        faces
    }

    /// The file name, then the separator and folder of a duplicate or nothing.
    fn parts(&self) -> (&str, &str) {
        self.title.split_at(self.name_end)
    }
}

/// What the title keeps of a tab, the inverse of [`tab_width`].
fn title_room(width: f32, icon: bool, active: bool) -> f32 {
    let icon = if icon { TAB_ICON } else { 0. };
    let close = if active { TAB_CLOSE } else { 0. };
    (width - close - icon - TAB_MARK - 2. * TAB_SIDE).max(0.)
}

/// Compare whole graphemes, so a different accent counts from its letter.
fn common_start(a: &str, b: &str) -> usize {
    graphemes(a)
        .zip(graphemes(b))
        .take_while(|((_, a), (_, b))| a == b)
        .map(|((_, a), _)| a.len())
        .sum()
}

/// Shorten a title to its room. A long folder gives way until only the start of
/// its difference shows, then the name does. `shared` is where that starts.
/// Return whether the filename itself lost any text.
fn fit_title(
    name: &str,
    folder: &str,
    shared: usize,
    room: f32,
    measure: impl Fn(&str) -> f32,
) -> (String, bool) {
    let whole = measure(name);
    if whole + measure(folder) <= room {
        return (format!("{name}{folder}"), false);
    }
    let folder = if folder.is_empty() {
        String::new()
    } else {
        let shared = shared.max(FOLDER_MARK.len());
        let cue = graphemes(&folder[shared..])
            .nth(FOLDER_CUE)
            .map_or(folder.len(), |(at, _)| shared + at);
        let least = measure(&format!("{}…", &folder[..cue])).min(room * FOLDER_SHARE);
        fit_folder(folder, shared, least.max(room - whole), &measure)
    };
    // The name takes what is left, so no gap opens before the folder.
    let fitted = fit_name(name, room - measure(&folder), &measure);
    let clipped = fitted != name;
    (fitted + &folder, clipped)
}

/// Keep the extension while it leaves room for some of the name.
fn fit_name(name: &str, room: f32, measure: impl Fn(&str) -> f32) -> String {
    let (stem, extension) = match name.rfind('.') {
        Some(dot) if dot > 0 && measure(&name[dot..]) <= room * EXTENSION_SHARE => {
            name.split_at(dot)
        }
        _ => (name, ""),
    };
    fit_middle(stem, extension, room, measure)
}

/// Cut the end if the difference still shows. Otherwise keep both ends of the
/// outer folder, which is the one that differs.
fn fit_folder(folder: &str, shared: usize, room: f32, measure: impl Fn(&str) -> f32) -> String {
    if measure(folder) <= room {
        return folder.to_owned();
    }
    let ends: Vec<usize> = graphemes(folder).map(|(at, _)| at).collect();
    let cut = |end: usize| format!("{}…", &folder[..end]);
    let fits = ends.partition_point(|&end| measure(&cut(end)) <= room);
    if let Some(&end) = ends[..fits].last()
        && end > shared
    {
        return cut(end);
    }
    let place = folder.strip_prefix(FOLDER_MARK).unwrap_or(folder);
    let measure = |text: &str| measure(&format!("{FOLDER_MARK}{text}"));
    let shown = match place.split_once(MAIN_SEPARATOR) {
        // Never show the outer folder whole, as if it held the file.
        Some((outer, _)) => fit_middle(outer, "", room.min(measure(outer) - 1.), measure),
        None => fit_middle(place, "", room, measure),
    };
    format!("{FOLDER_MARK}{shown}")
}

pub(super) fn title_width(window: &Window, title: &str) -> f32 {
    if title.is_empty() {
        return 0.;
    }
    let mut run = window.text_style().to_run(title.len());
    run.font.weight = TAB_TITLE_WEIGHT;
    window
        .text_system()
        .shape_line(title.to_owned().into(), px(TAB_TITLE_SIZE), &[run], None)
        .width
        .ceil()
        .into()
}

fn count_label(hidden: usize) -> String {
    if hidden > 99 {
        "99+".to_owned()
    } else {
        hidden.to_string()
    }
}

/// Reserve for the most tabs that can hide, so the count cannot change the fit.
fn overflow_width(window: &Window, tabs: usize) -> f32 {
    let widest = match tabs.saturating_sub(1) {
        0..=9 => "8",
        10..=99 => "88",
        _ => "99+",
    };
    // Focus borders and a pixel of rounding room on each side.
    title_width(window, widest) + OVERFLOW_GAP + side(Icon::ChevronDown, IconSize::Medium) + 6.
}

/// The listing that takes a read-only file's keys. An editor has its own focus.
fn reading_focus(screen: &Screen) -> Option<ControlId> {
    match screen {
        Screen::Example(_) => None,
        Screen::Inspection(_) => Some(super::inspection::LISTING),
    }
}

/// Recognize the Close tab shortcut. `Some(true)` runs it, while `Some(false)`
/// only consumes a repeat or a press where Close tab is not offered.
pub(super) fn close_request(event: &KeyDownEvent, offered: bool) -> Option<bool> {
    let m = event.keystroke.modifiers;
    let primary = if cfg!(target_os = "macos") {
        m.platform
    } else {
        m.control
    };
    (primary && !m.alt && !m.shift && event.keystroke.key == "w")
        .then_some(offered && !event.is_held)
}

fn tab_width(title: f32, icon: bool, active: bool) -> f32 {
    let icon = if icon { TAB_ICON } else { 0. };
    let label = (title + icon + TAB_MARK + 2. * TAB_SIDE).clamp(MIN_TAB, MAX_TAB);
    label + if active { TAB_CLOSE } else { 0. }
}

/// The title without its modified mark, which has a reserved place in the tab.
fn tab_title(tab: &Tab) -> String {
    let mut clean = tab.clone();
    clean.modified = false;
    clean.label()
}

/// The title and its icon share one ink. Selected ink is opaque in every theme.
fn tab_ink(p: Palette, active: bool) -> u32 {
    if active {
        p.theme.selected_tab_foreground().rgb
    } else {
        p.quiet
    }
}

/// GPUI keeps this view while the pointer rests, even as the tab changes.
struct TabHint {
    host: WeakEntity<Host>,
    id: OpenId,
    clipped: bool,
}

impl Render for TabHint {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(host) = self.host.upgrade() else {
            return gpui::div();
        };
        let host = host.read(cx);
        // A closed or replaced tab leaves nothing to describe.
        let text = if self.clipped {
            current_hint(&host.sessions, self.id)
        } else {
            current_details(&host.sessions, self.id).and_then(|details| tab_status_hint(&details))
        };
        pointer_hint(host.desktop_palette(window), text, window, cx)
    }
}

fn current_hint(sessions: &WindowSessions, id: OpenId) -> Option<String> {
    current_details(sessions, id).map(|details| tab_hint(&details))
}

fn current_details(sessions: &WindowSessions, id: OpenId) -> Option<FileDetails<'_>> {
    let (_, screen) = sessions.at(sessions.position(id)?)?;
    screen.details()
}

fn tab_status_hint(details: &FileDetails<'_>) -> Option<String> {
    if details.identity.modified {
        Some(text::MODIFIED.to_owned())
    } else {
        details
            .needs_confirmation()
            .then(|| details.state().to_owned())
    }
}

/// The full name, then the complete path or the lack of a saved destination.
fn tab_hint(details: &FileDetails<'_>) -> String {
    let file = &details.identity;
    format!(
        "{}\n{}",
        if !file.modified && details.needs_confirmation() {
            text::save_reason(&file.name, details.state())
        } else {
            text::tab_name(&file.name, file.modified)
        },
        details.destination_label()
    )
}

// Exercise the same registered input client throughout the three refusals.
// Native input methods may also finish the mark just before delivering a click.
#[cfg(feature = "native-checks")]
pub(super) fn exercise_composing_close<T: gpui::EntityInputHandler>(
    name: &'static str,
    mut sessions: WindowSessions,
    registered: fn(&Host, &gpui::App) -> gpui::Entity<T>,
) {
    use gpui::{MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput, point};
    use pell_views::presentation::files::Files;
    use std::time::{Duration, Instant};

    fn key(name: &'static str) -> PlatformInput {
        let mut keystroke = gpui::Keystroke::parse(name).expect("key");
        if name == "w" {
            keystroke.modifiers.platform = cfg!(target_os = "macos");
            keystroke.modifiers.control = !cfg!(target_os = "macos");
        }
        PlatformInput::KeyDown(KeyDownEvent {
            keystroke,
            is_held: false,
            prefer_character_input: false,
        })
    }

    let original = sessions.active_table_mut().map(|mut grid| {
        grid.set_selected(Some((1, 1)));
        grid.cell_text(1, 1).expect("cell")
    });
    let completed = Rc::new(Cell::new(false));
    let done = completed.clone();
    let title = "Composition and Close";
    pell_platform::run(title, move |window, cx| {
        let view =
            crate::build_host(title, sessions, Some((Files::native(&[]), None)), None)(window, cx);
        let executor = cx.background_executor().clone();
        cx.spawn_in(window, async move |host, cx| {
            let until = Instant::now() + Duration::from_secs(3);
            while !cx
                .update(|window, _| window.is_window_active())
                .expect("window")
            {
                assert!(Instant::now() < until, "window must be active");
                executor.timer(Duration::from_millis(20)).await;
            }
            host.update_in(cx, |host, window, cx| host.focus_editor(window, cx))
                .expect("focus");
            if original.is_some() {
                cx.update(|window, cx| {
                    window.draw(cx).clear(cx);
                    window.dispatch_event(key("f2"), cx);
                })
                .expect("edit cell");
            }
            let input = cx
                .update(|window, cx| {
                    window.draw(cx).clear(cx);
                    let input = host.read_with(cx, registered).expect("host");
                    input.update(cx, |client, cx| {
                        client.replace_and_mark_text_in_range(Some(0..0), "日", None, window, cx)
                    });
                    input
                })
                .expect("mark");
            for route in ["shortcut", "outside", "tab", "window", "unmark"] {
                host.update_in(cx, |host, _, _| host.file_failure = None)
                    .expect("reset message");
                cx.update(|window, cx| window.draw(cx).clear(cx))
                    .expect("draw");
                match route {
                    "shortcut" => {
                        cx.update(|window, cx| {
                            window.dispatch_event(key("w"), cx);
                        })
                        .expect("shortcut");
                    }
                    "window" => host
                        .update_in(cx, Host::close_window)
                        .expect("window close"),
                    _ => {
                        let position = cx
                            .update(|window, cx| {
                                let position = host
                                    .read_with(cx, |host, _| {
                                        let header = host.tabs.header.as_ref().expect("header");
                                        let Fit::Visible { active_width, .. } = &header.tabs else {
                                            panic!("visible tab")
                                        };
                                        point(
                                            px(header.strip.start
                                                + pell_design::ISLAND_INSET
                                                + *active_width
                                                - TAB_CLOSE
                                                + TAB_CLOSE_FACE / 2.),
                                            px(frame::TOP + 16.),
                                        )
                                    })
                                    .expect("tab");
                                if route == "unmark" {
                                    input.update(cx, |client, cx| client.unmark_text(window, cx));
                                }
                                window.dispatch_event(
                                    PlatformInput::MouseDown(MouseDownEvent {
                                        button: MouseButton::Left,
                                        position,
                                        click_count: 1,
                                        ..Default::default()
                                    }),
                                    cx,
                                );
                                position
                            })
                            .expect("down");
                        cx.update(|window, cx| {
                            window.draw(cx).clear(cx);
                            let position = if route == "outside" {
                                point(px(2.), px(100.))
                            } else {
                                position
                            };
                            window.dispatch_event(
                                PlatformInput::MouseUp(MouseUpEvent {
                                    button: MouseButton::Left,
                                    position,
                                    click_count: 1,
                                    ..Default::default()
                                }),
                                cx,
                            );
                        })
                        .expect("up");
                    }
                }
                if route == "unmark" {
                    break;
                }
                cx.update(|window, cx| {
                    window.draw(cx).clear(cx);
                    host.read_with(cx, |host, cx| {
                        assert!(host.dialog.is_none());
                        if let Some(original) = &original {
                            let cell = host.table_cell_input().expect("still editing").read(cx);
                            assert_eq!(cell.value(), original.as_str());
                            assert_eq!(cell.submittable(), None);
                        }
                        assert_eq!(
                            host.file_failure,
                            (route != "outside").then_some(text::CLOSE_COMPOSING),
                            "{route}"
                        );
                    })
                    .expect("host");
                    input.update(cx, |client, cx| {
                        assert_eq!(client.marked_text_range(window, cx), Some(0..1), "{route}");
                        assert_eq!(
                            client
                                .text_for_range(0..1, &mut None, window, cx)
                                .as_deref(),
                            Some("日")
                        );
                    });
                })
                .expect("still composing");
            }
            if let Some(original) = original {
                // A changed cell submits asynchronously. Close again once accepted.
                let until = Instant::now() + Duration::from_secs(3);
                let expected = format!("日{original}");
                while !host
                    .update_in(cx, |host, _, _| {
                        host.sessions
                            .active_table_mut()
                            .and_then(|grid| grid.cell_text(1, 1))
                            .as_ref()
                            == Some(&expected)
                    })
                    .expect("table")
                {
                    assert!(Instant::now() < until, "cell edit must reach the document");
                    executor.timer(Duration::from_millis(20)).await;
                }
                host.update_in(cx, Host::close_window).expect("retry");
            } else {
                host.read_with(cx, |host, _| {
                    let Some(Screen::Example(p)) = host.sessions.active() else {
                        panic!("note")
                    };
                    let input = p.source_input().expect("text");
                    assert_eq!(input.text, "日");
                    assert!(input.marked.is_none());
                })
                .expect("note");
            }
            host.update_in(cx, |host, window, _| {
                assert!(host.dialog.is_some());
                assert!(
                    host.file_lifecycle
                        .decision()
                        .expect("question")
                        .request()
                        .has_edits()
                );
                done.set(true);
                crate::native_pass(name);
                window.remove_window();
            })
            .expect("ordinary edit");
        })
        .detach();
        view
    });
    assert!(completed.get());
}

#[cfg(feature = "native-checks")]
pub(super) fn close_host_wakes_and_observes_occluded_controls(name: &'static str) {
    use gpui::{MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput, point};
    use pell_views::{operations::CloseScope, presentation::files::Files};
    use std::time::Duration;

    // Leave the read unanswered using the host's no-reader path. Restore
    // Files before rendering so its real header control remains available.
    fn begin(host: &mut Host, window: &mut Window, cx: &mut Context<Host>) {
        let files = host.files.take();
        host.start_close_check(CloseScope::Window, window, cx);
        host.files = files;
        assert!(host.checking_close(cx));
    }

    let files = Files::native(&[]);
    let path = std::env::current_dir().expect("folder").join("Cargo.toml");
    let sessions = WindowSessions::new(files.open(path).expect("document").into());
    let done = Rc::new(Cell::new(false));
    let completed = done.clone();
    let title = "Close checks";
    pell_platform::run(title, move |window, cx| {
        let mut view = crate::build_host(title, sessions, Some((files, None)), None)(window, cx);
        begin(&mut view, window, cx);
        let executor = cx.background_executor().clone();
        cx.spawn_in(window, async move |host, cx| {
            for action in ["escape", "cancel", "typing", "text", "files", "deadline"] {
                if action != "escape" {
                    host.update_in(cx, begin).expect("begin");
                }
                if action == "deadline" {
                    executor.timer(Duration::from_millis(2300)).await;
                    host.update_in(cx, |host, window, cx| {
                        assert!(!host.checking_close(cx));
                        assert!(host.dialog.is_some());
                        completed.set(true);
                        crate::native_pass(name);
                        window.remove_window();
                    })
                    .expect("deadline");
                    return;
                }
                if matches!(action, "escape" | "cancel") {
                    executor.timer(Duration::from_millis(350)).await;
                    host.update_in(cx, |host, window, cx| {
                        assert!(
                            host.check_notice(crate::window_palette(window), cx)
                                .is_some()
                        );
                    })
                    .expect("notice");
                }
                let release = cx
                    .update(|window, cx| {
                        window.refresh();
                        window.draw(cx).clear(cx);
                        if matches!(action, "escape" | "typing") {
                            window.dispatch_event(
                                PlatformInput::KeyDown(KeyDownEvent {
                                    keystroke: gpui::Keystroke::parse(if action == "escape" {
                                        "escape"
                                    } else {
                                        "x"
                                    })
                                    .expect("key"),
                                    is_held: false,
                                    prefer_character_input: false,
                                }),
                                cx,
                            );
                            return None;
                        }
                        let size = window.viewport_size();
                        let position = match action {
                            "files" => host
                                .read_with(cx, |host, _| {
                                    let header = host.tabs.header.as_ref().expect("header");
                                    point(px(header.files.start + 16.), px(frame::TOP + 16.))
                                })
                                .expect("Files"),
                            "cancel" => point(size.width - px(46.), size.height - px(66.)),
                            _ => point(size.width / 2., size.height / 2.),
                        };
                        window.dispatch_event(
                            PlatformInput::MouseDown(MouseDownEvent {
                                button: MouseButton::Left,
                                position,
                                click_count: 1,
                                ..Default::default()
                            }),
                            cx,
                        );
                        Some(position)
                    })
                    .expect("input");
                if let Some(position) = release {
                    cx.update(|window, cx| {
                        window.dispatch_event(
                            PlatformInput::MouseUp(MouseUpEvent {
                                button: MouseButton::Left,
                                position,
                                click_count: 1,
                                ..Default::default()
                            }),
                            cx,
                        );
                    })
                    .expect("release");
                }
                host.update_in(cx, |host, window, cx| {
                    if action == "files" {
                        assert!(host.document_pane(window).start > 0., "Files dock opened");
                    }
                    assert!(!host.checking_close(cx), "{action}");
                    assert_eq!(
                        host.file_failure,
                        matches!(action, "text" | "typing").then_some(text::CLOSE_STOPPED),
                        "{action}"
                    );
                    assert!(host.dialog.is_none());
                })
                .expect("canceled");
            }
        })
        .detach();
        view
    });
    assert!(done.get());
}

// A successful process exit alone would also pass when AppKit drops the edit.
// Require the post-event question and unchanged bytes before the PASS marker.
#[cfg(all(feature = "native-checks", target_os = "macos"))]
pub(super) fn edited_quit_keeps_note(name: &'static str) {
    use pell_views::presentation::files::Files;
    use std::{fs, time::Duration};

    let path = std::env::current_dir()
        .expect("fixture directory")
        .join("note.txt");
    assert_eq!(fs::read(&path).expect("fixture"), b"original");
    let files = Files::native(&[]);
    let mut sessions = WindowSessions::new(files.open(path.clone()).expect("note").into());
    let Some(Screen::Example(note)) = sessions.active_mut() else {
        panic!("editor")
    };
    note.insert_source(&note.source_input().expect("input"), None, "x")
        .expect("edit");
    let title = "Edited quit";
    pell_platform::run(title, move |window, cx| {
        let view = crate::build_host(title, sessions, Some((files, None)), None)(window, cx);
        let executor = cx.background_executor().clone();
        cx.spawn_in(window, async move |host, cx| {
            assert!(pell_platform::send_test_quit());
            for _ in 0..150 {
                executor.timer(Duration::from_millis(20)).await;
                if host
                    .read_with(cx, |host, _| host.dialog.is_some())
                    .expect("still open")
                    && pell_platform::test_quit_refused()
                {
                    assert_eq!(fs::read(&path).expect("note"), b"original");
                    host.update_in(cx, |host, window, _| {
                        assert!(
                            host.file_lifecycle
                                .decision()
                                .expect("question")
                                .request()
                                .has_edits()
                        );
                        crate::native_pass(name);
                        window.remove_window();
                    })
                    .expect("question");
                    return;
                }
            }
            panic!("quit did not ask about the edit");
        })
        .detach();
        view
    });
}

#[cfg(test)]
mod tests {
    fn actions(screen: &Screen, pending: Pending) -> Vec<(Home, Tool, Action)> {
        super::actions(screen, pending, OpenId::new())
    }
    fn more_actions(
        screen: &Screen,
        pending: Pending,
        plus: bool,
        file: bool,
    ) -> Vec<(Tool, Action)> {
        super::more_actions(screen, pending, plus, file, OpenId::new())
    }
    use super::*;
    use crate::sidebar::takes_lost_focus;
    use header_layout::document_header;

    #[test]
    fn desktop_header_only_offers_the_table_source_switch() {
        use pell_views::presentation::{
            Gallery, Inspection, Presenter, SourcePage, SourceSpan, gallery_table,
        };

        assert!(header_destination(&untitled()).is_none());
        let mut reader = Inspection::new(|_| {
            Ok(SourcePage {
                offset: 0,
                spans: vec![SourceSpan::Text("plain".into())],
                editable: Some((b"", "plain".into())),
                more: false,
            })
        });
        let page = reader.take_read().expect("plain text").execute();
        assert!(reader.deliver(page));
        let (copy, _) = reader.present().edit_copy.expect("editable copy");
        let plain = reader
            .promote(copy.activation.expect("edit"))
            .expect("plain text");
        assert!(header_destination(&Screen::Example(plain)).is_none());
        let reader = Inspection::new(|_| unreachable!("header reads nothing"));
        assert!(header_destination(&Screen::Inspection(reader)).is_none());
        let gallery = Presenter::gallery(Gallery::default());
        assert!(header_destination(&Screen::Example(gallery)).is_none());

        let mut sample = Screen::Example(Presenter::source_fixture());
        for expected in [Tool::ViewNote, Tool::ViewSource] {
            assert!(header_destination(&sample).is_none());
            let Screen::Example(p) = &mut sample else {
                unreachable!()
            };
            let other = p.present().view_destination().expect("sample switch");
            assert_eq!(other.tool, Some(expected));
            p.activate(other.activation.expect("switch sample"));
        }

        let mut sessions = gallery_table::small_session();
        for expected in [Tool::ViewSource, Tool::ViewTable] {
            let screen = sessions.active_mut().expect("document");
            let other = header_destination(screen).expect("desktop switch");
            assert_eq!(other.tool, Some(expected));
            assert!(
                more_actions(screen, Pending::Nothing, false, false)
                    .iter()
                    .any(
                        |(tool, action)| *tool == expected && matches!(action, Action::Control(..))
                    )
            );
            let Screen::Example(p) = screen else {
                unreachable!()
            };
            p.activate(other.activation.expect("switch document"));
        }
    }

    #[test]
    fn desktop_table_dispatch_has_one_action_per_tool_and_a_shared_destination() {
        let sessions = pell_views::presentation::gallery_table::small_session();
        let screen = sessions.active().expect("document");
        let open = sessions.active_id().expect("open");
        let commands = super::actions(screen, Pending::Nothing, open);
        for (i, (_, tool, _)) in commands.iter().enumerate() {
            assert!(!commands[..i].iter().any(|(_, other, _)| other == tool));
        }
        assert!(commands.iter().any(|(home, tool, action)| matches!(
            (home, tool, action),
            (Home::More, Tool::ViewSource, Action::Control(..))
        )));
        assert!(commands.iter().any(|(_, tool, action)| {
            matches!((tool, action), (Tool::FilterRows, Action::Table(key, _)) if key.open == open)
        }));
        assert!(
            commands
                .iter()
                .any(|(_, _, action)| matches!(action, Action::Command(FileCommand::SaveAs)))
        );
        assert!(!super::actions(screen, Pending::Opens, open).iter().any(
            |(_, _, action)| matches!(
                action,
                Action::Command(FileCommand::SaveAs | FileCommand::Save)
            )
        ));
    }

    #[test]
    fn desktop_table_menu_refreshes_after_a_projection_changes_the_frame() {
        let mut sessions = pell_views::presentation::gallery_table::small_session();
        let open = sessions.active_id().expect("table");
        let list = |sessions: &WindowSessions| {
            super::actions(sessions.active().expect("active"), Pending::Nothing, open)
                .into_iter()
                .map(|(_, tool, action)| (tool, action))
                .collect::<Vec<_>>()
        };
        let rows = carry_rows(Vec::new(), list(&sessions), || ());
        assert!(same_commands(&rows, &list(&sessions)));
        crate::content::table::grid(&mut sessions)
            .expect("grid")
            .set_compact(true);
        assert!(!same_commands(&rows, &list(&sessions)));
    }

    #[test]
    fn tabs_reserve_the_modified_mark_and_an_active_close_control() {
        assert_eq!(tab_width(60., true, false), 106.);
        assert_eq!(tab_width(60., true, true), 133.);
        assert_eq!(tab_width(60., false, true), 113.);
        assert_eq!(tab_width(1., false, false), MIN_TAB);
        // The title's button stops at 185 px. The close control adds its own width.
        assert_eq!(tab_width(900., true, false), 185.);
        assert_eq!(tab_width(900., true, true), 212.);
    }

    /// Fit titles that share a name. Six pixels for each character is close to
    /// the average.
    fn fit<const N: usize>(name: &str, folders: [&str; N], room: f32) -> [String; N] {
        let folders = folders.map(|folder| folder.replace('/', std::path::MAIN_SEPARATOR_STR));
        std::array::from_fn(|index| {
            let folder = &folders[index];
            let shared = folders
                .iter()
                .filter(|other| *other != folder)
                .map(|other| common_start(folder, other))
                .max()
                .unwrap_or(0);
            let measure = |text: &str| 6. * text.chars().count() as f32;
            let (fitted, _) = fit_title(name, folder, shared, room, measure);
            assert!(measure(&fitted) <= room, "{fitted} is wider than {room}");
            fitted.replace(std::path::MAIN_SEPARATOR, "/")
        })
    }

    #[test]
    fn a_duplicate_title_that_fits_stays_whole() {
        for active in [false, true] {
            for icons in [false, true] {
                let width = tab_width(100., icons, active);
                assert_eq!(title_room(width, icons, active), 100.);
            }
        }
        assert_eq!(fit("x.md", [" · src"], 60.), ["x.md · src"]);
        assert_eq!(fit("Plan.md", [""], 42.), ["Plan.md"]);
    }

    #[test]
    fn tab_hover_needs_a_shortened_name_even_when_the_folder_is_shortened() {
        let measure = |text: &str| 6. * text.chars().count() as f32;
        let name = "Survey.txt";
        let fit = |width, icons| fit_title(name, "", 0, title_room(width, icons, true), measure);
        assert_eq!(fit(113., false), (name.to_owned(), false));
        assert!(fit(113., true).1);
        assert!(fit(112., false).1);

        let folder = " · alpha-project";
        let (fitted, clipped) = fit_title(name, folder, 0, 110., measure);
        assert!(fitted.starts_with(name) && fitted.ends_with('…'));
        assert!(!clipped);
        let (fitted, clipped) = fit_title(name, folder, 0, 68., measure);
        assert!(!fitted.starts_with(name));
        assert!(clipped);
    }

    #[test]
    fn a_crowded_duplicate_keeps_its_name_and_the_start_of_the_difference() {
        let room = title_room(tab_width(900., true, true), true, true);
        assert_eq!(room, 139.);
        let folders = [" · alpha-project/src", " · bravo-project/src"];
        assert_eq!(
            fit("Travel notes.md", folders, room),
            ["Travel notes.md · alph…", "Travel notes.md · brav…"]
        );
        assert_eq!(
            fit("x.md", folders, room),
            ["x.md · alpha-project/s…", "x.md · bravo-project/s…"]
        );
        // A draft with the same name has no folder to compare.
        assert_eq!(
            fit("Travel notes.md", [" · alpha-project/src"], room),
            ["Travel notes.md · alph…"]
        );
        // The shortest active title still keeps a part of each.
        assert_eq!(
            fit("Travel notes.md", folders, 72.),
            ["…s.md · alp…", "…s.md · bra…"]
        );
    }

    #[test]
    fn crowded_folders_with_the_same_start_stay_different() {
        assert_eq!(
            fit(
                "Travel notes.md",
                [" · project-alpha/src", " · project-bravo/src"],
                139.
            ),
            ["Tra…tes.md · project-a…", "Tra…tes.md · project-b…"]
        );
        // An outer folder is never shown as if it held the file itself.
        assert_eq!(
            fit("x.md", [" · project-a/src", " · project-b/src"], 90.),
            ["x.md · pro…ct-a", "x.md · pro…ct-b"]
        );
    }

    #[test]
    fn a_crowded_folder_keeps_accents_and_joined_emoji_whole() {
        // Each room ends inside a grapheme, which then goes as one.
        assert_eq!(
            fit("x.md", [" · Cafe\u{301} de Paris"], 72.),
            ["x.md · Caf…"]
        );
        assert_eq!(
            fit("x.md", [" · Ski 👩\u{200D}🚀 trips"], 78.),
            ["x.md · Ski …"]
        );
    }

    #[test]
    fn duplicate_folders_differ_from_the_start_of_a_grapheme() {
        let start = " · Caf".len();
        assert_eq!(common_start(" · Cafe\u{301}", " · Cafe\u{300}"), start);
        assert_eq!(common_start(" · Cafe", " · Cafe\u{301}"), start);
        assert_eq!(
            common_start(" · 👩\u{200D}🚀", " · 👩\u{200D}🔬"),
            FOLDER_MARK.len()
        );
    }

    #[test]
    fn a_long_extension_does_not_replace_the_name() {
        assert_eq!(fit("Notes.verylongextension", [""], 60.), ["Note…nsion"]);
        assert_eq!(fit(".gitignore-of-old", [""], 60.), [".git…f-old"]);
        assert_eq!(fit("Long meeting notes.md", [""], 60.), ["Lon…tes.md"]);
    }

    #[test]
    fn only_a_duplicate_title_gives_its_folder_a_part_of_its_own() {
        use pell_views::presentation::Inspection;
        let reader = |path: &str| {
            let reader = Inspection::new(|_| unreachable!("a title reads nothing"));
            Screen::Inspection(reader.with_path(path.into()))
        };
        // The separator inside this name is not where its folder begins.
        let screens = [
            reader("Engadin/Day · 1.md"),
            reader("Journal/Day · 1.md"),
            reader("Journal/Plan.md"),
            untitled(),
            untitled(),
        ];
        let ids = screens.each_ref().map(|_| OpenId::new());
        let items = ids.into_iter().zip(screens.iter().map(Screen::details));
        let faces = TabFace::all(shell::tabs(items, ids[0]).into_iter().zip(&screens));
        assert_eq!(faces[0].parts(), ("Day · 1.md", " · Engadin"));
        assert_eq!(faces[1].parts(), ("Day · 1.md", " · Journal"));
        assert_eq!(faces[2].parts(), ("Plan.md", ""));
        for draft in &faces[3..] {
            assert_eq!(draft.parts(), (draft.title.as_str(), ""));
        }
        assert_eq!(faces[0].shared, FOLDER_MARK.len());
        assert_eq!(faces[2].shared, 0);
        // Screen readers and the drag preview get the whole title.
        assert_eq!(faces[0].title, "Day · 1.md · Engadin");

        let screens = [reader("a/src/x.md"), reader("b/src/x.md")];
        let ids = screens.each_ref().map(|_| OpenId::new());
        let items = ids.into_iter().zip(screens.iter().map(Screen::details));
        let nested = TabFace::all(shell::tabs(items, ids[0]).into_iter().zip(&screens));
        for (face, outer) in nested.iter().zip(["a", "b"]) {
            let (name, folder) = face.parts();
            assert_eq!(name, "x.md");
            assert!(folder.starts_with(&format!(" · {outer}")));
            // The spoken name carries the same difference.
            assert!(text::tab_name(&face.title, true).contains(folder));
        }
    }

    #[test]
    fn a_decision_keeps_the_header_passive_through_its_own_save() {
        assert_eq!(HeaderState::new(false, false), HeaderState::Live);
        assert_eq!(HeaderState::new(false, true), HeaderState::Disabled);
        for saving in [false, true] {
            assert_eq!(HeaderState::new(true, saving), HeaderState::Passive);
        }
    }

    /// Whether the search takes focus from a header control under a cover.
    fn search_takes(header: &header_layout::DocumentHeader, held: Held) -> bool {
        takes_lost_focus(true, false, stand_in(header, held).is_some(), true)
    }

    fn header_input(
        client: f32,
        active: usize,
        overflow: f32,
    ) -> header_layout::HeaderInput<'static> {
        let caption = pell_platform::Caption::Overlay {
            right: px(138.25),
            height: px(32.),
        };
        let pane = Bounds {
            start: 0.,
            end: client,
        };
        crate::chrome::Chrome::layout(caption, px(client)).header_input(
            px(client),
            pane,
            true,
            &[180.; 12],
            active,
            overflow,
        )
    }

    #[test]
    fn desktop_table_focus_order_skips_folded_controls() {
        for client in [430., 1080.] {
            for view in [true, false] {
                let mut input = header_input(client, 0, 43.);
                input.view = view;
                let header = header_layout::document_header_with_styles(input, view);
                assert!(matches!(header.tabs, Fit::Visible { .. }));
                if view {
                    assert_eq!(stand_in(&header, Held::View), None);
                }
                let order = trailing_controls(
                    &header,
                    Some("file"),
                    Some("view"),
                    header.brush.map(|_| "brush"),
                    "more",
                )
                .collect::<Vec<_>>();
                let expected = match (client > 430., view) {
                    (true, true) => vec!["file", "view", "brush", "more"],
                    (false, true) => vec!["view", "brush", "more"],
                    (true, false) => vec!["file", "more"],
                    (false, false) => vec!["more"],
                };
                assert_eq!(order, expected);
                assert_eq!(
                    stand_in(&header, Held::File),
                    (client == 430.).then_some(MORE)
                );
            }
        }
    }

    #[test]
    fn a_focused_tab_moved_out_of_view_over_files_continues_on_the_overflow() {
        let mut sessions = WindowSessions::new(untitled());
        for _ in 1..12 {
            sessions.add_background(untitled());
        }
        let header = |sessions: &WindowSessions| {
            document_header(header_input(1080., sessions.active_index(), 43.))
        };
        let before = header(&sessions);
        let Fit::Visible { tabs, .. } = &before.tabs else {
            panic!("visible tabs");
        };
        let last = tabs.end - 1;
        assert!(last > sessions.active_index() && tabs.end < sessions.count());
        assert_eq!(stand_in(&before, Held::Tab(last)), None);

        // Alt+Right moves the last visible tab behind the overflow control.
        let (id, _) = sessions.at(last).expect("last visible tab");
        assert!(sessions.shift_tab(id, pell_views::window::Shift::Later));
        let at = sessions.position(id).expect("moved tab");
        let after = header(&sessions);
        assert_eq!(stand_in(&after, Held::Tab(at)), Some(OVERFLOW));
        assert!(!search_takes(&after, Held::Tab(at)));
    }

    #[test]
    fn a_focused_file_or_plus_folded_over_files_continues_on_more() {
        let wide = document_header(header_input(1080., 0, 49.));
        for held in [Held::File, Held::Plus] {
            assert_eq!(stand_in(&wide, held), None);
        }
        // With File folded, 154.75 px remain for a 104 px tab, a 2 px gap
        // and the overflow count. One more pixel folds Plus into More.
        let narrow = document_header(header_input(430., 0, 48.));
        assert_eq!(stand_in(&narrow, Held::File), Some(MORE));
        assert!(!search_takes(&narrow, Held::File));
        assert_eq!(stand_in(&narrow, Held::Plus), None);
        let narrowest = document_header(header_input(430., 0, 49.));
        for held in [Held::File, Held::Plus] {
            assert_eq!(stand_in(&narrowest, held), Some(MORE));
            assert!(!search_takes(&narrowest, held));
        }
    }

    fn labels(list: Vec<(Tool, Action)>) -> Vec<&'static str> {
        list.into_iter().map(|(tool, _)| tool.label()).collect()
    }

    #[test]
    fn native_settings_blockers_withdraw_the_row_and_restore_it_on_refresh() {
        let screen = untitled();
        let active = Some((&screen, OpenId::new()));
        for (page, document) in [
            (Page::More, None),
            (Page::More, active),
            (Page::Actions, active),
        ] {
            let compose = |pending, available| {
                command_page(page, document, pending, None, available).expect("commands")
            };
            let initial = compose(Pending::Nothing, true);
            assert!(
                initial
                    .iter()
                    .any(|(_, action)| matches!(action, Action::Settings))
            );
            let mounted = carry_rows(Vec::new(), initial, || ());
            for blocked in [
                compose(Pending::Nothing, false),
                compose(Pending::Opens, true),
                compose(Pending::Save, true),
            ] {
                assert!(!same_commands(&mounted, &blocked));
                assert!(
                    blocked
                        .iter()
                        .all(|(_, action)| !matches!(action, Action::Settings))
                );
                assert_eq!(blocked.is_empty(), document.is_none());
                let withdrawn = carry_rows(Vec::new(), blocked, || ());
                assert!(!same_commands(&withdrawn, &compose(Pending::Nothing, true)));
            }
            assert!(same_commands(&mounted, &compose(Pending::Nothing, true)));
        }
    }

    #[test]
    fn settings_is_a_single_named_command_in_more_even_without_a_document() {
        let screen = untitled();
        let empty_commands = |page| command_page(page, None, Pending::Nothing, None, true);
        let empty = empty_commands(Page::More).expect("empty menu");
        assert_eq!(empty.len(), 1);
        assert!(empty_commands(Page::Actions).is_none());
        assert!(empty_commands(Page::Start).is_none());
        for rows in [
            empty,
            more_actions(&screen, Pending::Nothing, true, true),
            more_actions(&screen, Pending::Nothing, false, false),
        ] {
            let entries = rows
                .iter()
                .filter(|(_, action)| matches!(action, Action::Settings))
                .collect::<Vec<_>>();
            assert_eq!(entries.len(), 1);
            let tool = entries[0].0;
            assert_eq!(tool.label(), pell_views::preferences::labels::SETTINGS);
            assert_eq!(tool.icon(), Icon::Settings);
        }
        let (label, keys) = pell_views::preferences::labels::SETTINGS_SHORTCUT;
        assert_eq!(
            (label, keys),
            if cfg!(target_os = "macos") {
                ("⌘,", "Meta+,")
            } else {
                ("Ctrl+,", "Control+,")
            }
        );
    }

    #[test]
    fn more_takes_over_folded_controls_and_always_leads_to_every_action() {
        let screen = untitled();
        let more = |screen: &Screen, plus, file| {
            labels(more_actions(screen, Pending::Nothing, plus, file))
        };
        assert_eq!(
            more(&screen, true, true),
            [
                Tool::Find.label(),
                text::DOCUMENT_OVERVIEW,
                Tool::Settings.label(),
                text::ALL_ACTIONS
            ]
        );
        assert_eq!(
            more(&screen, true, false),
            [
                text::SAVE,
                text::DETAILS,
                text::CLOSE_TAB,
                Tool::Find.label(),
                text::DOCUMENT_OVERVIEW,
                Tool::Settings.label(),
                text::ALL_ACTIONS,
            ]
        );
        assert_eq!(
            more(&screen, false, false)[..3],
            [text::NEW, text::OPEN, text::RECENT]
        );
        let listed: Vec<_> = actions(&screen, Pending::Nothing)
            .into_iter()
            .map(|(_, tool, _)| tool.label())
            .collect();
        // Everything More can show, apart from its own link, is in the full list.
        for label in more(&screen, false, false) {
            assert!(
                label == text::ALL_ACTIONS || listed.contains(&label),
                "{label}"
            );
        }
    }

    #[test]
    fn folded_commands_follow_pending_file_work() {
        let screen = untitled();
        for (pending, hidden) in [
            (Pending::Nothing, &[][..]),
            (
                Pending::Opens,
                &[text::SAVE, text::CLOSE_TAB, Tool::Settings.label()][..],
            ),
            (
                Pending::Save,
                &[
                    text::NEW,
                    text::OPEN,
                    text::SAVE,
                    text::CLOSE_TAB,
                    Tool::Settings.label(),
                ][..],
            ),
        ] {
            let without = |mut list: Vec<&'static str>| {
                list.retain(|label| !hidden.contains(label));
                list
            };
            assert_eq!(
                labels(more_actions(&screen, pending, false, false)),
                without(labels(more_actions(
                    &screen,
                    Pending::Nothing,
                    false,
                    false
                )))
            );
        }
    }

    #[test]
    fn an_open_menu_follows_changes_in_both_directions_and_keeps_focus_targets() {
        let screen = untitled();
        let open = OpenId::new();
        let wide = || super::more_actions(&screen, Pending::Nothing, true, true, open);
        let narrow = || super::more_actions(&screen, Pending::Nothing, false, false, open);
        let saving = || super::more_actions(&screen, Pending::Save, false, false, open);
        let steps = [narrow(), saving(), narrow(), wide()];

        let mut slot = 0;
        let mut fresh = || {
            slot += 1;
            slot
        };
        let mut rows = carry_rows(Vec::new(), wide(), &mut fresh);
        assert!(same_commands(&rows, &wide()));
        let mut other = wide();
        let target = other.iter_mut().find_map(|(_, action)| match action {
            Action::Find(key) => Some(key),
            _ => None,
        });
        target.expect("Find in wide menu").open = OpenId::new();
        assert!(!same_commands(&rows, &other));
        let slot_of = |rows: &[MenuRow<i32>], tool| {
            let row = rows.iter().find(|row| row.entry == Entry::Tool(tool));
            row.map(|row| row.focus)
        };
        let link = slot_of(&rows, Tool::AllActions);
        let mut retired = Vec::new();
        for next in steps {
            assert!(!same_commands(&rows, &next));
            let before: Vec<i32> = rows.iter().map(|row| row.focus).collect();
            let expected = labels(next.clone());
            rows = carry_rows(rows, next, &mut fresh);
            let shown: Vec<&str> = rows.iter().map(|row| row.entry.label()).collect();
            assert_eq!(shown, expected);
            // The link survives every step and stays last.
            assert_eq!(slot_of(&rows, Tool::AllActions), link);
            assert_eq!(rows.last().map(|row| row.focus), link);
            // A command that comes back gets a new target.
            assert!(rows.iter().all(|row| !retired.contains(&row.focus)));
            retired.extend(
                before
                    .into_iter()
                    .filter(|slot| rows.iter().all(|row| row.focus != *slot)),
            );
        }
        assert!(!retired.is_empty());
    }

    #[test]
    fn every_command_has_an_icon_and_a_way_back_does_not_look_like_a_way_on() {
        let screen = untitled();
        let mut icons = Vec::new();
        for (_, tool, _) in actions(&screen, Pending::Nothing) {
            let icon = Entry::Tool(tool).icon();
            assert!(!icons.contains(&icon), "{tool:?} repeats an icon");
            icons.push(icon);
        }
        let on = Entry::Tool(Tool::AllActions);
        let back = Entry::Tool(Tool::BackToActions);
        assert_eq!(on.label(), back.label());
        assert_ne!(on.icon(), back.icon());
        let recent = Entry::File("Lake.csv · Trips".into(), FileType::Table);
        assert_eq!(recent.icon(), Icon::Table);
    }

    #[test]
    fn a_shorter_window_reveals_the_focused_row_without_undoing_a_manual_scroll() {
        let menu = Menu {
            page: Page::Actions,
            trigger: Trigger::More,
            rows: Vec::new(),
            scroll: ScrollHandle::new(),
            revealed: Cell::new(None),
            overview: None,
        };
        let client = |height| gpui::size(px(430.), px(height));
        let last = Some(11);
        // End focuses the last row while the whole menu fits.
        assert_eq!(menu.reveal(last, client(720.), 1, false), last);
        // The rows stay the same, but the shorter window hides the focused one.
        assert_eq!(menu.reveal(last, client(390.), 1, false), last);
        // A wheel scroll redraws at the same size and keeps its position.
        for _ in 0..2 {
            assert_eq!(menu.reveal(last, client(390.), 1, false), None);
        }
        // Growing the window, moving focus and new rows each reveal it once.
        assert_eq!(menu.reveal(last, client(500.), 1, false), last);
        assert_eq!(menu.reveal(Some(0), client(500.), 1, false), Some(0));
        assert_eq!(menu.reveal(Some(0), client(500.), 2, false), Some(0));
        assert_eq!(menu.reveal(Some(0), client(500.), 2, false), None);
        // A pointer press must not move the row beneath it, even afterwards.
        assert_eq!(menu.reveal(Some(3), client(500.), 2, true), None);
        assert_eq!(menu.reveal(Some(3), client(500.), 2, false), None);
        assert_eq!(menu.reveal(None, client(390.), 2, false), None);
    }

    #[test]
    fn a_key_after_an_unfinished_press_lets_a_shorter_window_reveal_its_row() {
        let menu = Menu {
            page: Page::Actions,
            trigger: Trigger::More,
            rows: Vec::new(),
            scroll: ScrollHandle::new(),
            revealed: Cell::new(None),
            overview: None,
        };
        let key = |key, is_held| KeyDownEvent {
            keystroke: gpui::Keystroke::parse(key).expect("menu key"),
            is_held,
            prefer_character_input: false,
        };
        let client = |height| gpui::size(px(430.), px(height));
        let last = Some(11);
        // Press a row, then release outside it. No click arrives to end the press.
        let mut press = Some(());
        assert_eq!(menu.reveal(Some(2), client(720.), 1, press.is_some()), None);
        // A repeat of the activating key belongs to its press.
        for held in ["enter", "space"] {
            retire_press(&mut press, &key(held, true));
            assert_eq!(press, Some(()));
        }
        retire_press(&mut press, &key("end", false));
        assert_eq!(press, None);
        assert_eq!(menu.reveal(last, client(720.), 1, press.is_some()), last);
        assert_eq!(menu.reveal(last, client(390.), 1, press.is_some()), last);
        // Held navigation and a fresh activation retire an older press too.
        for event in [key("down", true), key("tab", false), key("enter", false)] {
            let mut press = Some(());
            retire_press(&mut press, &event);
            assert_eq!(press, None);
        }
    }

    #[test]
    fn pages_opened_from_more_stay_under_it() {
        for page in [Page::More, Page::Actions, Page::Overview] {
            assert!(Trigger::new(page, None) == Trigger::More);
        }
        assert!(Trigger::new(Page::Start, None) == Trigger::Plus);
        for section in Section::ALL {
            let list = Page::List(section);
            assert!(Trigger::new(list, None) == Trigger::Overflow);
            for open in [Trigger::Plus, Trigger::More] {
                assert!(Trigger::new(list, Some(open)) == open);
            }
        }
    }

    #[test]
    fn choosing_a_heading_uncovers_the_note_but_opening_the_list_does_not() {
        assert!(Action::Heading(0).shows_text());
        for page in [Page::Overview, Page::Actions, Page::List(Section::Tabs)] {
            assert!(!Action::Page(page).shows_text());
        }
        // Saving in place leaves Files open.
        assert!(!Action::Command(FileCommand::Save).shows_text());
    }

    #[test]
    fn headings_and_live_lists_scroll_themselves() {
        assert!(Page::Overview.section().is_none());
        for page in [Page::Overview, Page::Document] {
            assert!(!page.scrolls_rows());
        }
        for section in Section::ALL {
            assert!(Page::List(section).section() == Some(section));
            assert!(!Page::List(section).scrolls_rows());
        }
        for page in [Page::Start, Page::More, Page::Actions] {
            assert!(page.scrolls_rows());
        }
    }

    #[test]
    fn every_list_keeps_a_route_from_the_menus() {
        let screen = untitled();
        for pending in [Pending::Nothing, Pending::Opens, Pending::Save] {
            let all = actions(&screen, pending);
            for section in Section::ALL {
                assert!(
                    all.iter()
                        .any(|(_, tool, action)| tool.label() == section.label()
                            && matches!(action, Action::Page(Page::List(to)) if *to == section)),
                    "{section:?}"
                );
            }
            // Document overview has no other home.
            assert!(
                more_actions(&screen, pending, true, true)
                    .iter()
                    .any(|(_, action)| matches!(action, Action::Page(Page::Overview)))
            );
        }
    }

    #[test]
    fn a_passive_face_keeps_the_style_without_a_role_or_cursor() {
        let mut live = div()
            .id("tab")
            .role(Role::Tab)
            .aria_label("Notes")
            .w(px(185.))
            .text_size(px(TAB_TITLE_SIZE))
            .cursor_pointer();
        assert_eq!(gpui::Element::a11y_role(&live), Some(Role::Tab));
        let mut expected = live.style().clone();
        assert!(expected.mouse_cursor.is_some());
        expected.mouse_cursor = None;

        let mut passive = passive_face(live);
        assert_eq!(gpui::Element::a11y_role(&passive), None);
        assert_eq!(*passive.style(), expected);
    }

    #[test]
    fn the_selected_icon_uses_the_title_ink_in_both_schemes() {
        use pell_design::appearance::ColorScheme;
        for scheme in [ColorScheme::Light, ColorScheme::Dark] {
            let p = Palette::for_scheme(scheme);
            let selected = p.theme.selected_tab_foreground();
            assert_eq!(selected.alpha, 1.);
            assert_eq!(tab_ink(p, true), selected.rgb);
            assert_eq!(tab_ink(p, false), p.quiet);
        }
    }

    #[test]
    fn a_tab_hint_keeps_the_full_name_and_location() {
        use pell_views::presentation::Inspection;
        let name = format!("{}.txt", "long-name-".repeat(12));
        let path = Path::new("projects").join("renovation").join(&name);
        let reader =
            Inspection::new(|_| unreachable!("the hint reads nothing")).with_path(path.clone());
        let screen = Screen::Inspection(reader);
        let details = screen.details().expect("file details");
        let location = CloseRequest::native_label(path.as_os_str());
        assert_eq!(tab_hint(&details), format!("{name}\n{location}"));

        let screen = untitled();
        let mut details = screen.details().expect("draft details");
        let draft = details.identity.name.clone();
        assert_eq!(tab_status_hint(&details), None);
        assert_eq!(
            tab_hint(&details),
            format!("{draft}\n{}", text::NO_DESTINATION)
        );
        details.identity.modified = true;
        assert_eq!(tab_status_hint(&details).as_deref(), Some(text::MODIFIED));
        let edited = text::tab_name(&draft, true);
        assert_eq!(
            tab_hint(&details),
            format!("{edited}\n{}", text::NO_DESTINATION)
        );
    }

    #[test]
    fn close_wait_distinguishes_files_cancel_text_and_repeat_close() {
        use modal::Target;
        assert_eq!(check_press(Some(Target::Files(4)), 7), Activity::Cancel);
        assert_eq!(
            check_press(Some(Target::Desktop(7, CLOSE_TAB)), 7),
            Activity::Keep
        );
        assert_eq!(check_press(None, 7), Activity::Work);
        let mut event = KeyDownEvent {
            keystroke: gpui::Keystroke::parse("x").expect("typing"),
            is_held: false,
            prefer_character_input: false,
        };
        assert_eq!(check_key(&event, false), Activity::Work);
        event.keystroke.key = "escape".into();
        assert_eq!(check_key(&event, false), Activity::Cancel);
        for key in ["platform", "control", "alt", "shift", "function"] {
            event.keystroke.key = key.into();
            assert_eq!(check_key(&event, false), Activity::Keep);
        }
        event.keystroke.key = "w".into();
        event.keystroke.modifiers.platform = cfg!(target_os = "macos");
        event.keystroke.modifiers.control = !cfg!(target_os = "macos");
        for held in [false, true] {
            event.is_held = held;
            assert_eq!(check_key(&event, false), Activity::Keep);
        }
    }

    #[test]
    fn close_shortcut_runs_once_and_only_where_it_is_offered() {
        let press = |key: &'static str, is_held| {
            let mut keystroke = gpui::Keystroke::parse(key).expect("close key");
            keystroke.modifiers.platform = cfg!(target_os = "macos");
            keystroke.modifiers.control = !cfg!(target_os = "macos");
            KeyDownEvent {
                keystroke,
                is_held,
                prefer_character_input: false,
            }
        };
        assert_eq!(close_request(&press("w", false), true), Some(true));
        // Consume these so nothing behind the menu sees them.
        assert_eq!(close_request(&press("w", true), true), Some(false));
        assert_eq!(close_request(&press("w", false), false), Some(false));
        for key in ["shift-w", "alt-w", "s"] {
            assert_eq!(close_request(&press(key, false), true), None);
        }
        let mut plain = press("w", false);
        plain.keystroke.modifiers = Default::default();
        assert_eq!(close_request(&plain, true), None);
    }

    #[test]
    fn pending_opens_hold_a_tab_but_not_an_empty_window() {
        assert_eq!(CloseRoute::new(false, || true), CloseRoute::Held);
        assert_eq!(CloseRoute::new(false, || false), CloseRoute::Tab);
        let route = CloseRoute::new(true, || panic!("nothing left to protect"));
        assert_eq!(route, CloseRoute::Window);
    }

    #[test]
    fn a_retained_tab_hint_follows_edits_save_as_and_close() {
        use pell_views::{operations::FileLifecycle, presentation::files::Files};
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("pell-tab-hint-{}-{unique}", std::process::id()));
        // Fail on a collision. Cleanup must only touch what this test created.
        std::fs::create_dir(&dir).expect("new test directory");
        // Checked saves refuse the symlink in the usual macOS temporary path.
        let dir = dir.canonicalize().expect("resolved test directory");
        let path = dir.join("saved note.txt");

        let mut sessions = WindowSessions::new(untitled());
        let id = sessions.active_id().expect("active item");
        let clean = current_hint(&sessions, id).expect("draft hint");
        assert!(clean.ends_with(text::NO_DESTINATION));

        let Some(Screen::Example(presenter)) = sessions.active_mut() else {
            panic!("editor")
        };
        let input = presenter.source_input().expect("input");
        presenter.replace_source(&input, "text").expect("edit");
        let edited = current_hint(&sessions, id).expect("edited hint");
        assert!(edited.contains(text::MODIFIED));

        let mut flow = FileLifecycle::default();
        flow.open_menu();
        let picker = flow
            .start_picker(FileKind::SaveAs, sessions.file_source())
            .expect("picker");
        let Some(PickerCompletion::Job(job)) = flow.picked(
            picker,
            sessions.file_source(),
            Ok::<_, ()>(Some(path.clone())),
        ) else {
            panic!("save job")
        };
        let Ok(work) = sessions.start_write(&mut flow, job) else {
            panic!("write")
        };
        let delivery = work.execute(Files::native(&[]));
        let settled = sessions.deliver_write(&mut flow, delivery);
        assert!(matches!(settled, Some((owner, FileCompletion::Saved)) if owner == id));

        // Another tab becomes active and moves nothing the hint relies on.
        let other = sessions.add(untitled());
        let saved = current_hint(&sessions, id).expect("saved hint");
        assert!(saved.starts_with("saved note.txt\n"));
        assert!(saved.ends_with("saved note.txt"));
        assert!(!saved.contains(text::MODIFIED) && !saved.contains(text::NO_DESTINATION));

        assert!(sessions.activate(id));
        crate::close::checked_close(&mut sessions, pell_views::operations::CloseScope::Tab);
        assert!(matches!(sessions.finish_close(), CloseStep::Removed(closed) if closed == id));
        assert_eq!(current_hint(&sessions, id), None);
        assert_eq!(current_hint(&sessions, other), Some(clean));

        // Windows cannot remove a file while a saved version holds it open.
        drop((sessions, flow));
        std::fs::remove_file(&path).expect("remove saved note");
        std::fs::remove_dir(&dir).expect("remove empty test directory");
    }

    #[test]
    fn overflow_counts_stay_short() {
        for (hidden, expected) in [(1, "1"), (99, "99"), (100, "99+")] {
            assert_eq!(count_label(hidden), expected);
        }
    }

    #[test]
    fn the_first_edit_marks_the_tab_without_changing_its_title() {
        let sessions = WindowSessions::new(untitled());
        let id = sessions.active_id().expect("active item");
        let mut tab = shell::tabs(
            sessions.items().map(|(id, screen)| (id, screen.details())),
            id,
        )
        .remove(0);
        assert!(tab.active);
        let clean = tab_title(&tab);
        assert_eq!(text::tab_name(&clean, tab.modified), clean);
        tab.modified = true;
        assert_eq!(tab_title(&tab), clean);
        assert_ne!(text::tab_name(&clean, tab.modified), clean);
    }

    #[test]
    fn leaving_files_focuses_the_listing_of_a_read_only_file() {
        use pell_views::presentation::Inspection;
        let reader = Screen::Inspection(Inspection::new(|_| unreachable!("focus reads nothing")));
        // Page Down is handled there, not on the application root.
        assert_eq!(reading_focus(&reader), Some(crate::inspection::LISTING));
        assert_eq!(reading_focus(&untitled()), None);
    }

    fn untitled() -> Screen {
        Screen::Example(pell_views::presentation::Presenter::untitled())
    }

    #[test]
    fn native_state_follows_its_tab_and_retires_with_it() {
        // Stand in for the fields `Host` mounts, which need a window to build.
        fn mount(mounted: &mut NativeState, mut next: NativeState) -> NativeState {
            next.exchange(
                &mut mounted.scroll,
                &mut mounted.byte_metrics,
                &mut mounted.attention,
                |viewport| std::mem::swap(viewport, &mut mounted.viewport),
            );
            next
        }
        let at = |y| gpui::point(px(0.), px(y));
        let mut workspace = WindowSessions::new(untitled());
        let mut tabs = Tabs::default();
        let mut mounted = NativeState::default();
        let first = workspace.active_id().expect("active item");
        mounted.viewport.offset = at(120.);
        mounted.scroll.set_offset(gpui::point(px(-87.), px(-40.)));
        mounted.byte_metrics = crate::content::ByteMetrics::fixture(first, px(850.));

        let warning = Some(("Nothing inserted.", 1));
        assert_eq!(mounted.attention.live(warning, false), Some(1));
        assert_eq!(mounted.attention.live(None, true), None);

        // A new tab starts clean and leaves the previous state parked.
        let second = workspace.add(untitled());
        let outgoing = mount(&mut mounted, NativeState::default());
        tabs.parked.insert(first, outgoing);
        assert_eq!(mounted.viewport.offset, at(0.));
        assert_eq!(mounted.scroll.offset(), at(0.));
        assert_eq!(mounted.byte_metrics.width(), None);
        assert_eq!(mounted.attention.live(warning, false), Some(1));
        mounted.viewport.offset = at(7.);
        mounted.viewport.follow = true;
        mounted.scroll.set_offset(at(-9.));
        mounted.byte_metrics = crate::content::ByteMetrics::fixture(second, px(515.));

        assert!(workspace.activate(first));
        let next = tabs.unpark(first);
        let outgoing = mount(&mut mounted, next);
        tabs.parked.insert(second, outgoing);
        assert_eq!(mounted.viewport.offset, at(120.));
        assert!(!mounted.viewport.follow);
        assert_eq!(mounted.scroll.offset(), gpui::point(px(-87.), px(-40.)));
        assert_eq!(mounted.byte_metrics.width(), Some(px(850.)));
        assert_eq!(mounted.attention.live(warning, false), None);

        // Closing the mounted tab restores its successor and keeps nothing else.
        crate::close::checked_close(&mut workspace, pell_views::operations::CloseScope::Tab);
        assert!(matches!(workspace.finish_close(), CloseStep::Removed(id) if id == first));
        assert_eq!(workspace.active_id(), Some(second));
        let next = tabs.unpark(second);
        drop(mount(&mut mounted, next));
        assert_eq!(mounted.viewport.offset, at(7.));
        assert!(mounted.viewport.follow);
        assert_eq!(mounted.scroll.offset(), at(-9.));
        assert_eq!(mounted.byte_metrics.width(), Some(px(515.)));
        assert_eq!(mounted.attention.live(warning, false), Some(1));
        assert!(tabs.parked.is_empty());
    }

    #[test]
    fn closing_a_previous_tab_does_not_strand_the_reader() {
        use pell_views::presentation::{Inspection, SourcePage, SourceSpan};
        let mut reader = Inspection::new(|_| {
            Ok(SourcePage {
                offset: 0,
                editable: None,
                spans: vec![SourceSpan::Text("ready".into())],
                more: false,
            })
        });
        let ticket = reader.page_id();
        let reply = reader.take_read().expect("page").execute();
        let mut workspace = WindowSessions::new(untitled());
        let previous = workspace.add(untitled());
        let target = workspace.add(Screen::Inspection(reader));
        assert!(workspace.activate(previous));
        crate::close::checked_close(&mut workspace, pell_views::operations::CloseScope::Tab);
        assert!(matches!(workspace.finish_close(), CloseStep::Removed(id) if id == previous));
        // Deliver to a parked reader, after its position changed.
        let (first, _) = workspace.at(0).expect("remaining tab");
        assert!(workspace.activate(first));
        let mut tabs = Tabs::default();
        let scroll = ScrollHandle::new();
        scroll.set_offset(gpui::point(px(0.), px(-30.)));
        tabs.parked.insert(
            target,
            NativeState {
                scroll: scroll.clone(),
                byte_metrics: crate::content::ByteMetrics::fixture(target, px(770.)),
                ..Default::default()
            },
        );
        assert_eq!(workspace.deliver_page(ticket, reply), Some(target));
        tabs.byte_metrics = crate::content::ByteMetrics::fixture(first, px(630.));
        tabs.reset_scroll(target);
        assert_eq!(tabs.parked[&target].byte_metrics.width(), None);
        assert_eq!(tabs.byte_metrics.width(), Some(px(630.)));
        assert_eq!(scroll.offset(), Default::default());
        assert!(workspace.activate(target));
        let Some(Screen::Inspection(reader)) = workspace.active() else {
            panic!("reader")
        };
        assert_eq!(reader.present().spans, &[SourceSpan::Text("ready".into())]);
    }
}
