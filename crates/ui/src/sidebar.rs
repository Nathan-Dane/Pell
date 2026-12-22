//! The Files sidebar beside the document. It docks where the editor keeps its
//! minimum width and otherwise opens as a sheet over the document. Either can
//! fill the window's width, which covers the document as a sheet does. This owns
//! its visibility, focus and controls. The window's browser owns the folder it
//! shows, and nothing here opens a file or changes a document.
use super::{
    ButtonKind, ControlId, Host, Palette, button,
    controls::{self, BUTTON_BORDER},
    desktop,
    field::TextField,
    files::{self, glyph::Glyph},
    icon::Hint,
    modal, surfaces,
};
use gpui::{
    AnyElement, Context, Div, FocusHandle, KeyDownEvent, Pixels, Role, SharedString, Size,
    Stateful, Window, div, prelude::*, px, rgb,
};
use pell_design::{
    appearance::{BorderPolicy, BorderRole, Stroke, SurfaceRole, Theme},
    placement::{
        browser::{
            self, Area, Button, Contents, DEFAULT_WIDTH, LocationRow, PANEL_PADDING, PANEL_RADIUS,
            Placement, ROW_RADIUS, SEARCH_FOCUS_OUTSIDE, TOOL_RADIUS,
        },
        panels::Bounds,
    },
};
use pell_views::presentation::files::labels as text;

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
/// The resizable edge comes last in the focus order.
const SPLITTER: usize = 5;
/// The items of the open menu.
const FIRST_ITEM: usize = 6;
const CONTROLS: usize = FIRST_ITEM + popup::MAX_ITEMS;
/// The narrowest place for file messages beside a sheet. The default width
/// leaves this much in the smallest window. A wider sheet lists them inside.
const NOTICE_LANE: f32 = 156.;
const SEARCH_TEXT: f32 = 12.;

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

/// A place for focus, in the order Tab visits them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stop {
    Control(usize),
    Search,
    /// One stop, whatever it lists. Its own keys move between the rows.
    Tree,
}

fn stops(
    location: LocationRow,
    has_filter: bool,
    has_tree: bool,
    has_edge: bool,
) -> impl Iterator<Item = Stop> {
    let shown = |control: usize, shown: bool| shown.then_some(Stop::Control(control));
    [
        shown(BACK, location == LocationRow::CurrentWithBack),
        shown(BROWSE, location != LocationRow::Hidden),
        Some(Stop::Search),
        shown(CLEAR, has_filter),
        shown(SORT, true),
        if has_tree {
            Some(Stop::Tree)
        } else {
            shown(CHOOSE, true)
        },
        shown(SPLITTER, has_edge),
    ]
    .into_iter()
    .flatten()
}

/// Whether lost focus belongs to the search. A cover keeps focus inside. A dock
/// only recovers focus that one of its own controls had, while its search can
/// still take over.
fn takes_lost_focus(sheet: bool, owned: bool, search_rendered: bool) -> bool {
    sheet || (owned && search_rendered)
}

/// One of the measured buttons above the tree.
struct Tool {
    slot: usize,
    label: SharedString,
    place: Button,
    radius: f32,
    glyph: Glyph,
    activate: fn(&mut Host, &mut Window, &mut Context<Host>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Hidden,
    Dock,
    Sheet,
    /// The whole width over the document, in place of a dock or a sheet.
    Full,
}

/// Whether Files is showing. The dock is a lasting choice. A sheet is one
/// visit, so leaving it brings back a dock once the window is wide enough.
pub(super) struct Sidebar {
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
    /// The system's folder picker is open.
    picking: bool,
    /// Why the last folder choice failed. The next attempt clears it. A folder
    /// that could not be read reports through the browser's own state.
    choice_failure: Option<&'static str>,
    /// Changes with the mode, so a press cannot outlive the surface it began on.
    epoch: u64,
}

impl Default for Sidebar {
    fn default() -> Self {
        Self {
            open: false,
            sheet: false,
            fits: false,
            full: false,
            width: DEFAULT_WIDTH,
            drag: None,
            clicked: None,
            view: None,
            popup: None,
            picking: false,
            choice_failure: None,
            epoch: 0,
        }
    }
}

impl Sidebar {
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

    fn visible(&self) -> bool {
        self.mode() != Mode::Hidden
    }

    fn epoch(&self) -> u64 {
        self.epoch
    }

    /// Whether a control painted at this epoch can still act. An open menu
    /// takes input from everything here except its own items.
    fn admits(&self, epoch: u64, slot: Option<usize>) -> bool {
        let item = slot.is_some_and(|slot| slot >= FIRST_ITEM);
        self.epoch == epoch && self.popup.is_some() == item
    }

    fn change(&mut self, change: impl FnOnce(&mut Self)) -> bool {
        let before = self.mode();
        change(self);
        self.full &= self.visible();
        let changed = self.mode() != before;
        if changed {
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

    /// Fill the window's width, or go back to the dock or sheet that fits now.
    fn toggle_full(&mut self) {
        self.change(|sidebar| sidebar.full = !sidebar.full);
    }

    /// Uncover the document without giving up a dock, even one that is waiting
    /// for space.
    pub(super) fn dismiss_sheet(&mut self) -> bool {
        self.change(|sidebar| {
            sidebar.sheet = false;
            sidebar.full = false;
        })
    }

    /// Close what covers the document. A full dock closes with it, while one
    /// that is waiting for space stays.
    fn close_cover(&mut self) -> bool {
        self.covers()
            && self.change(|sidebar| {
                sidebar.open &= !sidebar.fits;
                sidebar.sheet = false;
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

/// Strip a text field down to its text, which the search's own face surrounds.
fn bare_field<E: Styled>(field: E, area: Area, origin: (f32, f32)) -> E {
    within(field, area, origin)
        .border_0()
        .px_0()
        .rounded(px(0.))
        .bg(gpui::transparent_black())
        .shadow(Vec::new())
}

/// The line outside the search field while it has focus. High contrast keeps one
/// at rest. Otherwise the wash alone marks the field.
fn search_edge(theme: Theme, focused: bool) -> Option<Stroke> {
    let stroke = if focused {
        theme.focus_ring().stroke
    } else if theme.borders == BorderPolicy::HighContrast {
        theme.border(BorderRole::Field)?
    } else {
        return None;
    };
    Some(Stroke {
        width: SEARCH_FOCUS_OUTSIDE,
        ..stroke
    })
}

/// Whether file messages fit between a sheet and the window's edge.
fn notices_beside(place: &Placement) -> bool {
    place.pane.end - place.panel.right() >= NOTICE_LANE
}

impl Host {
    /// Whether a sheet or the full sidebar covers the document.
    pub(super) fn sheet_open(&self) -> bool {
        self.sidebar.covers()
    }

    /// Whether the sidebar keeps input from the rest of the window, as a sheet
    /// or with one of its menus.
    pub(super) fn sidebar_modal(&self) -> bool {
        self.sheet_open() || self.sidebar.popup.is_some()
    }

    /// Whether a menu, decision panel or sheet keeps input from the document.
    pub(super) fn modal_open(&self) -> bool {
        self.panel.is_some() || self.sidebar_modal()
    }

    pub(super) fn document_pane(&self, window: &Window) -> Bounds {
        self.sidebar.pane(&self.sidebar_place(window))
    }

    fn sidebar_place(&self, window: &Window) -> Placement {
        let depth = self.chrome(window).depth;
        self.sidebar.place(window.viewport_size(), depth)
    }

    /// Whether nothing above the sidebar owns input.
    fn sidebar_ready(&self) -> bool {
        self.files.is_some()
            && self.panel.is_none()
            && self.dialog.is_none()
            && !self.file_locked()
            && self.file_lifecycle.review().is_none()
    }

    pub(super) fn sidebar_current(&self, epoch: u64) -> bool {
        self.sidebar.admits(epoch, None) && self.sidebar_ready()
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
            || (0..CONTROLS).any(|slot| self.buttons.get(&control_id(slot)) == Some(focus))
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
        takes_lost_focus(self.sheet_open(), owned, search.is_rendered(window)).then_some(search)
    }

    /// Match the sidebar to the window before anything is placed.
    pub(super) fn settle_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Without a document Files stays hidden. Its form, width, search and
        // place wait here until the next one arrives.
        if self.files.is_none() || self.window_empty() {
            self.sidebar.popup = None;
            return;
        }
        // A menu, decision or native picker replaces what covers the document.
        let mut changed = !self.sidebar_ready() && self.sidebar.dismiss_sheet();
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
        if self.sidebar.visible() {
            let fits = self.sidebar_contents(window, cx).visible_rows;
            self.fit_tree(fits, window);
        }
    }

    /// Where everything goes inside the open panel.
    fn sidebar_contents(&self, window: &Window, cx: &gpui::App) -> Contents {
        let (location, has_filter) = self.sidebar_parts(cx);
        self.sidebar_place(window).contents(location, has_filter)
    }

    /// Whether the location row and Clear show. A location away from the picked
    /// folder always has an earlier one to return to.
    fn sidebar_parts(&self, cx: &gpui::App) -> (LocationRow, bool) {
        let location = if self.sessions.browser().can_go_back() {
            LocationRow::CurrentWithBack
        } else {
            LocationRow::Hidden
        };
        let view = self.sidebar.view.as_ref();
        let has_filter = view.is_some_and(|view| !view.search.read(cx).blank());
        (location, has_filter)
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
        self.modal_press = None;
        if !self.sidebar.visible() {
            // A pointer press opens the dock without taking focus. A sheet
            // always takes it, which cancels a mark that survived the press.
            self.open_sidebar(keyboard, window, cx);
            return;
        }
        let inside = self.sheet_open() || self.sidebar_focused(window, cx);
        self.sidebar.close();
        if inside {
            self.focus_files(window, cx);
        }
        cx.notify();
    }

    fn focus_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let files = self.button_focus(FILES_BUTTON, cx).clone();
        window.focus(&files, cx);
    }

    /// Escape or a press outside closes a sheet or the full sidebar and gives
    /// focus to the Files button. Leaving for a document goes to its text instead.
    fn dismiss_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.sidebar.close_cover() {
            return;
        }
        self.modal_press = None;
        if self.sidebar_ready() {
            self.focus_files(window, cx);
        } else {
            self.focus_screen(window, cx);
        }
        cx.notify();
    }

    /// Leave a sheet or the full sidebar for the document. A dock stays, at its
    /// usual width.
    pub(super) fn leave_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sidebar.dismiss_sheet() {
            self.modal_press = None;
            self.focus_screen(window, cx);
            cx.notify();
        }
    }

    fn sidebar_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.escape_sidebar_drag(event, window, cx) {
            return;
        }
        // Controls see this key later and can start their own press.
        files::retire_press(&mut self.modal_press, event);
        if self.search_composing(window, cx) {
            // The window must not move focus either. Other keys still reach
            // the platform, which may turn them into text.
            if matches!(event.keystroke.key.as_str(), "tab" | "escape") {
                cx.stop_propagation();
            }
            return;
        }
        // No key passes an open menu to the controls behind it.
        let used = if self.sidebar.popup.is_some() {
            self.popup_key(event, window, cx)
        } else {
            self.splitter_key(event, window, cx)
                || self.escape_sidebar(event, window, cx)
                || self.wrap_sheet(event, window, cx)
                || self.tree_key(event, window, cx)
        };
        if used {
            window.prevent_default();
            cx.stop_propagation();
        }
    }

    /// Escape empties the search, then leaves Files. Only a dock stays open.
    fn escape_sidebar(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(escape) = modal::Escape::from_event(event) else {
            return false;
        };
        if escape == modal::Escape::Fresh && !self.clear_search(window, cx) {
            if self.sheet_open() {
                self.dismiss_sheet(window, cx);
            } else {
                self.focus_screen(window, cx);
            }
        }
        true
    }

    /// Keep Tab inside a sheet or the full sidebar at either end. Between them,
    /// and in a dock, the window moves focus in the order everything is placed.
    fn wrap_sheet(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.sheet_open() || !controls::is_traversal(&event.keystroke) {
            return false;
        }
        let (location, has_filter) = self.sidebar_parts(cx);
        let has_edge = self.sidebar.mode() != Mode::Full;
        let order: Vec<Stop> = stops(location, has_filter, self.has_tree(), has_edge).collect();
        let at = order
            .iter()
            .position(|stop| self.at_stop(*stop, window, cx));
        let last = order.len() - 1;
        let next = match (at, event.keystroke.modifiers.shift) {
            // Assistive technology can move focus outside the sheet.
            (None, _) => Stop::Search,
            (Some(0), true) => order[last],
            (Some(at), false) if at == last => order[0],
            _ => return false,
        };
        let focus = match next {
            Stop::Control(slot) => Some(self.button_focus(control_id(slot), cx).clone()),
            Stop::Search => Some(self.mount_browser(window, cx)),
            Stop::Tree => self.tree_focus(),
        };
        self.tab_navigation = true;
        if let Some(focus) = focus {
            window.focus(&focus, cx);
        }
        cx.notify();
        true
    }

    fn at_stop(&self, stop: Stop, window: &Window, cx: &gpui::App) -> bool {
        let view = self.sidebar.view.as_ref();
        match stop {
            Stop::Control(slot) => self.sidebar_control_focused(slot, window),
            Stop::Search => {
                view.is_some_and(|view| view.search.read(cx).focus().is_focused(window))
            }
            Stop::Tree => view.is_some_and(|view| view.tree.is_focused(window)),
        }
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
        tool: Tool,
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
            .when(live, |el| {
                el.tooltip(move |_, cx| cx.new(|_| Hint(p, label.clone())).into())
            })
            .child(within(div(), icon, inset).child(tool.glyph.element(icon.width, p.ink)))
    }

    /// The row above the search, away from the picked folder.
    fn location_row(
        &mut self,
        place: browser::Location,
        origin: (f32, f32),
        live: bool,
        p: Palette,
        cx: &Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let mut row = Vec::new();
        if let Some(back) = place.back {
            let tool = Tool {
                slot: BACK,
                label: text::PREVIOUS_LOCATION.into(),
                place: back,
                radius: ROW_RADIUS,
                glyph: Glyph::Back,
                activate: Self::previous_location,
            };
            row.push(self.tool(tool, origin, live, p, cx));
        }
        let location = self.sessions.browser().location();
        let (name, path) = location.map_or_else(Default::default, |location| {
            (location.label, location.full_path)
        });
        let tool = Tool {
            slot: BROWSE,
            label: format!("{} · {name}", text::BROWSE_LOCATIONS).into(),
            place: place.browse,
            radius: ROW_RADIUS,
            glyph: Glyph::Folder,
            activate: Self::browse_folders,
        };
        let target = place.browse.target;
        let inset = (target.left + BUTTON_BORDER, target.top + BUTTON_BORDER);
        let label = within(div(), place.label, inset)
            .flex()
            .items_center()
            .text_size(px(SEARCH_TEXT))
            .child(
                div()
                    .truncate()
                    .child(gpui::Text::new_inaccessible(name.into())),
            );
        row.push(
            self.tool(tool, origin, live, p, cx)
                .when(live, |el| el.aria_description(path))
                .child(label),
        );
        row
    }

    /// The search field. Its magnifier and padding belong to it, as a press
    /// there starts typing.
    fn search_face(
        &self,
        place: &browser::Search,
        origin: (f32, f32),
        live: bool,
        p: Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let field = &self.sidebar.view.as_ref()?.search;
        let inner = (place.field.left, place.field.top);
        let input = if live {
            let label = text::SEARCH_FILES;
            let input = TextField::element(field, "files-search", label, p, false, cx);
            bare_field(input, place.input, inner).into_any_element()
        } else {
            let input = TextField::paint_only(field, p, cx);
            bare_field(input, place.input, inner).into_any_element()
        };
        let secondary = p.theme.files_secondary().rgb;
        let hint = field.read(cx).blank().then(|| {
            within(div(), place.input, inner)
                .flex()
                .items_center()
                .text_size(px(SEARCH_TEXT))
                .text_color(rgb(secondary))
                .child(
                    div()
                        .truncate()
                        .child(gpui::Text::new_inaccessible(text::SEARCH_FILES.into())),
                )
        });
        let focused = live && field.read(cx).focus().is_focused(window);
        let edge = search_edge(p.theme, focused);
        let wash = p.theme.control(ButtonKind::Quiet).hover;
        Some(
            within(div().id("files-search-field"), place.field, origin)
                .rounded(px(TOOL_RADIUS))
                .bg(surfaces::color(wash))
                .when(live, |el| {
                    el.cursor_text().on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|host, _, window, cx| {
                            window.prevent_default();
                            host.focus_search(window, cx);
                        }),
                    )
                })
                .child(
                    within(div(), place.icon, inner)
                        .child(Glyph::Find.element(place.icon.width, secondary)),
                )
                .children(hint)
                .child(input)
                .children(edge.map(|edge| surfaces::outside_edge(TOOL_RADIUS, edge))),
        )
    }

    /// The controls above the tree, in the order Tab visits them. The space for
    /// Create or add stays empty until it can create something.
    fn sidebar_tools(
        &mut self,
        contents: &Contents,
        origin: (f32, f32),
        live: bool,
        p: Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let mut tools = contents.location.map_or_else(Vec::new, |place| {
            self.location_row(place, origin, live, p, cx)
        });
        tools.extend(self.search_face(&contents.search, origin, live, p, window, cx));
        if let Some(clear) = contents.search.clear {
            let tool = Tool {
                slot: CLEAR,
                label: text::CLEAR_SEARCH.into(),
                place: clear,
                radius: TOOL_RADIUS,
                glyph: Glyph::Clear,
                activate: |host, window, cx| {
                    host.clear_search(window, cx);
                    host.focus_search(window, cx);
                },
            };
            tools.push(self.tool(tool, origin, live, p, cx));
        }
        let location = self.sessions.browser().location();
        let tool = Tool {
            slot: SORT,
            label: location
                .map_or_else(
                    || text::SORT.to_owned(),
                    |location| text::sort_in(&location.label),
                )
                .into(),
            place: contents.sort,
            radius: TOOL_RADIUS,
            glyph: Glyph::Sort,
            activate: |host, window, cx| {
                let anchor = host.sidebar_contents(window, cx).sort.target;
                let full = host.sidebar.full;
                host.open_popup(popup::Kind::Sort { full }, anchor, window, cx);
            },
        };
        let open = self.sidebar.sorting();
        let sort = self.tool(tool, origin, live, p, cx);
        tools.push(sort.when(live, |el| el.aria_expanded(open)));
        tools
    }

    /// Place the sidebar above the document and header. Behind a menu or
    /// decision a dock keeps its place but takes no input.
    pub(super) fn sidebar_layer(
        &mut self,
        root: Stateful<Div>,
        p: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let mode = self.sidebar.mode();
        if mode == Mode::Hidden || self.sidebar.view.is_none() {
            return root;
        }
        let live = self.sidebar_ready();
        let place = self.sidebar_place(window);
        let beside = notices_beside(&place);
        let contents = self.sidebar_contents(window, cx);
        let origin = (place.panel.left, place.panel.top);
        let tools = self.sidebar_tools(&contents, origin, live, p, window, cx);
        let body = self.tree_body(&contents, live, p, window, cx);
        let role = if mode == Mode::Dock {
            SurfaceRole::Space
        } else {
            SurfaceRole::SpaceSheet
        };
        let recipe = surfaces::recipe(p, role);
        // A dock's messages are in the document pane.
        let warnings = (mode != Mode::Dock && !beside)
            .then(|| self.sheet_warnings(contents.tree.width, p, window))
            .flatten();
        // The tree's whole rows can leave part of this space unused.
        let slot = Area {
            height: place.panel.bottom() - PANEL_PADDING - contents.tree.top,
            ..contents.tree
        };
        let panel = within(
            surfaces::paint(div().id("files-sidebar"), recipe),
            place.panel,
            (0., 0.),
        )
        .rounded(px(PANEL_RADIUS))
        .overflow_hidden()
        .text_color(rgb(p.ink))
        .text_size(px(pell_design::LABEL_SIZE))
        .children(tools)
        .child(
            within(div(), slot, origin)
                .flex()
                .flex_col()
                .child(body)
                .children(warnings),
        );
        if !live {
            return root.child(panel);
        }
        let panel = panel.occlude().child(desktop::press_release(cx));
        let splitter = self.sidebar_splitter(&place, p, window, cx);
        let popup = self.popup_layer(p, window, cx);
        if mode == Mode::Dock {
            let keys = |el: Stateful<Div>| el.capture_key_down(cx.listener(Self::sidebar_key));
            let panel = panel.role(Role::Navigation).aria_label(text::FILES);
            let root = root
                .child(keys(panel))
                .children(self.sidebar_edge(splitter.map(keys)))
                .children(popup.map(keys));
            return self.track_sidebar_drag(root, cx);
        }
        let backdrop = div()
            .absolute()
            .inset_0()
            .occlude()
            .on_any_mouse_down(cx.listener(|host, event, window, cx| {
                window.prevent_default();
                controls::clear_focus_cues(host, event, window, cx);
                host.dismiss_sheet(window, cx);
                cx.stop_propagation();
            }));
        // The edge reaches past the panel, which clips its children. This keeps
        // both, and the messages, inside the modal surface for screen readers.
        let sheet = div()
            .id("files-sheet")
            .absolute()
            .inset_0()
            .role(Role::Dialog)
            .aria_label(text::FILES)
            .a11y_synthetic_children(|b| b.parent_node().set_modal())
            .child(panel)
            .children(beside.then(|| self.sheet_notices(place.panel.right(), p, window)))
            .children(self.sidebar_edge(splitter))
            .children(popup);
        // The root hears every key here, including those on the edge.
        let root = root
            .capture_key_down(cx.listener(Self::sidebar_key))
            .child(backdrop)
            .child(sheet);
        self.track_sidebar_drag(root, cx)
    }

    /// File warnings inside a sheet too wide to leave room beside it. They take
    /// height from the tree, never from the controls, and scroll if they must.
    fn sheet_warnings(&self, width: f32, p: Palette, window: &Window) -> Option<AnyElement> {
        let progress = self.background_file_feedback();
        // Scrolling clips here, so leave a pixel for each message's outline.
        let notices = self.listed_file_notices(p, width - 2., progress, window);
        (!notices.is_empty()).then(|| {
            div()
                .id("sheet-warnings")
                // The tree gives way first, down to its last rows. Then these
                // scroll.
                .min_h_0()
                .mt(px(pell_design::ISLAND_INSET))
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
    use pell_views::{
        presentation::{Affinity, Anchor, Presenter, Selection},
        window::{Screen, WindowSessions},
    };

    fn wide() -> Sidebar {
        let mut sidebar = Sidebar::default();
        sidebar.settle(true, false);
        sidebar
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
        // Leaving the sheet keeps the dock for a wider window.
        assert!(used.dismiss_sheet());
        assert_eq!(used.mode(), Mode::Hidden);
        assert!(used.settle(true, false));
        assert_eq!(used.mode(), Mode::Dock);
        // Closing Files does not.
        used.close();
        used.settle(false, false);
        used.settle(true, false);
        assert_eq!(used.mode(), Mode::Hidden);
    }

    #[test]
    fn a_dock_returns_with_its_width_after_an_empty_window() {
        let mut sidebar = wide();
        sidebar.show();
        sidebar.width = 300.;
        // Closing the last tab dismisses only a sheet. Nothing settles until
        // the next document, by which time the window may be narrower.
        sidebar.dismiss_sheet();
        assert!(sidebar.settle(false, false));
        assert_eq!(sidebar.mode(), Mode::Hidden);
        sidebar.settle(true, false);
        assert_eq!((sidebar.mode(), sidebar.width), (Mode::Dock, 300.));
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
    fn a_menu_ends_with_the_surface_it_opened_from() {
        let mut sidebar = wide();
        sidebar.show();
        sidebar.popup = Some(popup::Popup::at_origin());
        // Redraws in the same form keep it.
        assert!(!sidebar.settle(true, true));
        assert!(sidebar.sorting());
        assert!(sidebar.settle(false, true));
        assert!(!sidebar.sorting());
    }

    #[test]
    fn an_open_menu_takes_input_from_every_other_control() {
        let mut sidebar = wide();
        sidebar.show();
        let epoch = sidebar.epoch();
        let behind = [None, Some(BACK), Some(SORT), Some(CHOOSE), Some(SPLITTER)];
        let items = [Some(FIRST_ITEM), Some(CONTROLS - 1)];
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
    fn the_search_has_one_thin_edge_when_focused_and_in_high_contrast() {
        use pell_design::appearance::ColorScheme;
        for scheme in [ColorScheme::Light, ColorScheme::Dark] {
            for borders in [
                BorderPolicy::Subtle,
                BorderPolicy::Defined,
                BorderPolicy::Minimal,
                BorderPolicy::HighContrast,
            ] {
                let theme = Theme {
                    scheme,
                    borders,
                    ..Theme::default()
                };
                let focused = search_edge(theme, true).expect("focus ring");
                assert_eq!(focused.width, 1.);
                assert_eq!(focused.color, theme.focus_ring().stroke.color);
                let rest = search_edge(theme, false);
                if borders == BorderPolicy::HighContrast {
                    let rest = rest.expect("high contrast edge");
                    assert_eq!(rest.width, 1.);
                    assert_eq!(rest.color.rgb, theme.palette().ink);
                } else {
                    assert_eq!(rest, None);
                }
            }
        }
    }

    #[test]
    fn tab_visits_what_is_shown_and_ends_at_the_edge() {
        use LocationRow::{CurrentWithBack, Hidden};
        let order = |location, has_filter, has_tree| {
            stops(location, has_filter, has_tree, true).collect::<Vec<_>>()
        };
        let control = Stop::Control;
        // Before a folder is chosen, its button stands in for the tree.
        assert_eq!(
            order(Hidden, false, false),
            [
                Stop::Search,
                control(SORT),
                control(CHOOSE),
                control(SPLITTER)
            ]
        );
        assert_eq!(
            order(Hidden, false, true),
            [Stop::Search, control(SORT), Stop::Tree, control(SPLITTER)]
        );
        assert_eq!(
            order(CurrentWithBack, true, true),
            [
                control(BACK),
                control(BROWSE),
                Stop::Search,
                control(CLEAR),
                control(SORT),
                Stop::Tree,
                control(SPLITTER),
            ]
        );
        // The full sidebar ends at the tree, or the way to one.
        for (has_tree, last) in [(true, Stop::Tree), (false, control(CHOOSE))] {
            let full: Vec<_> = stops(Hidden, false, has_tree, false).collect();
            assert_eq!(full, [Stop::Search, control(SORT), last]);
        }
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
            assert!(!sidebar.sorting() && sidebar.epoch() != epoch);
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
        // Escape, a press outside and the Files button close Files. It opens at
        // its usual width afterwards.
        let close: [fn(&mut Sidebar); 2] =
            [|sidebar| assert!(sidebar.close_cover()), Sidebar::close];
        for close in close {
            for (fits, usual) in [(true, Mode::Dock), (false, Mode::Sheet)] {
                let mut sidebar = full(fits);
                close(&mut sidebar);
                assert_eq!(sidebar.mode(), Mode::Hidden);
                sidebar.show();
                assert_eq!(sidebar.mode(), usual);
            }
        }
        // A dock is not a cover, and one waiting for space outlives it.
        let mut sidebar = wide();
        sidebar.show();
        assert!(!sidebar.close_cover());
        sidebar.toggle_full();
        sidebar.settle(false, true);
        assert!(sidebar.close_cover());
        assert_eq!(sidebar.mode(), Mode::Hidden);
        sidebar.settle(true, false);
        assert_eq!(sidebar.mode(), Mode::Dock);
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
        assert!(!takes_lost_focus(false, false, true));
        // Its own focused button went away, so the search takes over.
        assert!(takes_lost_focus(false, true, true));
        // The whole surface left the window. Its search cannot hold focus.
        assert!(!takes_lost_focus(false, true, false));
        for owned in [false, true] {
            assert!(takes_lost_focus(true, owned, true));
        }
    }

    #[test]
    fn only_a_dock_moves_the_document_pane() {
        let full = |client| Bounds {
            start: 0.,
            end: client,
        };
        let mut sidebar = Sidebar::default();
        for (client, start) in [(734., None), (735., Some(274.)), (1080., Some(274.))] {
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
            (430., 275., false),
            (430., MAX_WIDTH, false),
            (575., MAX_WIDTH, false),
            (576., MAX_WIDTH, true),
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
